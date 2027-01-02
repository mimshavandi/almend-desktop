## The chat screen: the conversation, its messages and the message box, the chat's title and its menu.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("chat") by ChatView.tsx, ChatTitle.tsx, chatMenu.tsx and the chat rows of Sidebar.tsx.
## "Chat" is also the name of the model slot a person chooses a model for; keep it the same wherever it names that slot.

### The chat's menu (the "…" on a sidebar row and the chat's title in the top bar)

# Menu entry: saves the chat as a folder on the computer. The "…" means a window follows.
menu-export = Export chat…

# Menu entry: pins the chat to the top of the sidebar.
menu-pin = Pin

# Menu entry: removes the chat from the pinned list.
menu-unpin = Unpin

# Menu entry that opens a submenu of projects; choosing one puts the chat in that project.
menu-move = Move to project

# Label for the group of projects in that submenu, read to screen readers. One word.
menu-project-group = Project

# Submenu choice: takes the chat out of any project.
menu-no-project = No project

# Submenu entry: creates a project and moves the chat into it. The "…" means a window follows.
menu-new-project = New project…

# Menu entry: renames the chat in place.
menu-rename = Rename

# Menu entry: deletes the chat. Shown in a warning colour.
menu-delete = Delete

# Why Rename, Delete, Pin and Export are switched off for a chat that has no messages yet. Shown as the entry's reason.
menu-unsaved = Send a message first

# Why Pin is switched off for an incognito chat (a chat that is not saved and is gone when it closes).
pin-incognito = Incognito chats can't be pinned

# Error toast when a menu action fails: exporting.
export-failed = Couldn't export the chat

# Error toast when a menu action fails: pinning.
pin-failed = Couldn't pin the chat

# Error toast when a menu action fails: unpinning.
unpin-failed = Couldn't unpin the chat

# Error toast when a menu action fails: moving the chat to a project.
move-failed = Couldn't move the chat

# Error toast when a menu action fails: creating a project.
new-project-failed = Couldn't open a new project

# Error toast when a menu action fails: renaming. Also the start of the longer message below.
rename-failed = Couldn't rename the chat

# Error under the name field when saving a new name failed. { $reason } is why, already a sentence (it may be in English).
rename-failed-reason = Couldn't rename the chat. { $reason }

# Error toast when a menu action fails: deleting.
delete-failed = Couldn't delete the chat

# Error under the name field when the name is empty or too long. { $max } is the most characters allowed, as a number.
title-invalid = A chat name is 1–{ $max } characters.

# Read to screen readers on the "Move to project" submenu when the chat is not in a project.
move-description-none = This chat isn't in a project. Choose one to give it that project's instructions.

# Read to screen readers on the "Move to project" submenu when the chat is in a project. { $project } is the project's name.
move-description-in = In { $project }. Its instructions apply from the next message.

# Screen-reader name of the field in which a chat is renamed.
chat-name-label = Chat name

# Screen-reader name of the "…" button on a chat's row in the sidebar. { $title } is the chat's title.
chat-actions-label = More actions for “{ $title }”

### The top bar: the chat's place (project and title)

# Screen-reader name of the navigation that shows the chat's project and title. One word.
chat-path-label = Chat

# Screen-reader name of the button that opens a chat's project. { $name } is the project's name.
open-project-label = Open project { $name }

# Screen-reader name of the chat's title, which opens the chat's menu. { $title } is the chat's title.
chat-title-menu-label = { $title }, chat actions

### The conversation

# Screen-reader name of the region that holds the conversation.
conversation-label = Conversation

# Button on the first-run notice about AI: closes the notice.
notice-dismiss = Got it

# Button: opens Settings at the page for AI providers (a provider is a company whose models the person can use with a key).
open-providers = Open Providers

# Notice while Almend checks the operating system's store for saved passwords and keys (the keychain).
keychain-checking = Checking your system keychain for saved API keys…

# Notice when models exist but none is chosen for chat.
choose-model-prompt = Choose a model for Chat.

# Button next to that notice, and in the message box when no model is chosen: opens the model choice.
choose-model-button = Choose a model

# Notice when no model can answer at all.
no-model-connected = No model connected. Download a model or add a provider key to start chatting.

# Button next to that notice, and in the message box: opens where a model is downloaded or a provider key is added.
connect-model-button = Connect a model

# Screen-reader text while the messages of a chat load. Never shown.
messages-loading = Loading messages

# Heading of a new, empty chat. A friendly question to the person.
welcome-title = What can I help with?

# Screen-reader name of the list of example prompts on an empty chat.
examples-label = Example prompts

# A suggested first message, shown on a button on an empty chat. Pressing it puts the sentence in the message box.
example-hash-map = Explain how a hash map works, with a short Rust example

# A suggested first message, shown on a button on an empty chat. Pressing it puts the sentence in the message box.
example-reply = Draft a polite reply declining a meeting

# A suggested first message, shown on a button on an empty chat. Pressing it puts the sentence in the message box.
example-checklist = Give me a checklist for reviewing a pull request

# Button next to an error when the chat's model can't answer: opens the model choice.
choose-another-model = Choose another model

# Button next to an error about a saved reasoning setting this version can't read: sets it back to Auto, the automatic level.
reset-to-auto = Reset to Auto

# Screen-reader name of a button in an error about a cloud model. { $name } is the name of a connected service, whose content the cloud model would otherwise be kept from seeing.
consent-allow-label = Allow { $name }'s content for cloud models

# Button in an error about a cloud model: lets the cloud model use a connected service's content. { $name } is the service's name.
consent-allow = Allow for { $name }

# Button in that error: switches to a model that runs on this computer.
consent-choose-local = Choose local model

# Spoken to screen readers (never shown) when a chat opens at a message that a memory came from.
found-said-memory = Showing the words a memory came from

# Spoken to screen readers (never shown) when a chat opens at a message that search found.
found-said-search = Showing the message found by search

# Label on the pill at the bottom of a chat opened from a memory: the highlighted words are where the memory came from.
found-pill-memory = The words a memory came from

# Label on the pill at the bottom of a chat opened from search. { $query } is what the person searched for.
found-pill-search = Found by search: { $query }

# Screen-reader name and tooltip of the pill's × button: removes the highlight.
found-clear = Clear highlight

# Button over the bottom of the messages, shown while the reader has scrolled up to read. Takes them to the newest line and back to following what is written; keep it short, it is on one line.
jump-latest = Jump to latest

### The message box

# Label of the message box, read to screen readers. Never shown.
message-label = Message

# Placeholder in the message box when a model is ready.
placeholder-ready = Message Almend

# Placeholder in the message box when no model is chosen for Chat yet.
placeholder-choose = Choose a model for Chat to start chatting

# Placeholder in the message box when no model is connected.
placeholder-connect = Connect a model to start chatting

# Hint under the message box about the keys that send and that start a new line.
composer-hint = Enter to send · Shift+Enter for a new line

# Button in the message box while an answer is being written: stops it. The keyboard shortcut is shown in its tooltip.
stop-answer = Stop answer

# Button in the message box: sends the message. The keyboard shortcut is shown in its tooltip.
send-message = Send message

# Screen-reader name of the "+" button in the message box, which opens a menu to add files and choose a skill.
add-menu-label = Add files and skills

# Tooltip note on the "+" button while an answer is being written: a change will count from the next message.
add-menu-next = Applies to your next message

# Menu entry: opens a window to choose files to attach to the message. The "…" means a window follows.
attach-files = Attach files…

# Reason the attach entry is switched off while files are being copied.
attach-busy = Adding files…

# Shown over the chat while files are dragged over it (#2053).
drop-title = Drop files to attach

# Under drop-title: what can be attached. 20 is the most files a chat holds.
drop-kinds = Documents and data files. Up to 20 in a chat.

# Shown over the chat while files are dragged over another part of the window, where a drop does nothing.
drop-elsewhere = Drop on the chat to attach

# Shown over an incognito chat while files are dragged over the window.
drop-incognito = Files can't be attached in an incognito chat.

# Shown over the chat while files are dragged and no model is connected.
drop-no-model = Connect a model to attach files.

# Error toast when attaching files failed.
attach-failed = Couldn't attach the files

# A skill is a saved set of instructions that changes how the assistant works. Name of the menu entry and its group of choices.
skill-menu = Skill

# Menu choice: use no skill in this chat.
skill-none = No skill

# Menu entry: opens the page where skills are managed.
manage-skills = Manage skills

# Error toast when the skills page can't be opened.
manage-skills-failed = Couldn't open the skills

# Error toast when choosing a skill failed.
skill-choose-failed = Couldn't choose the skill

# Read to screen readers on the Skill menu entry.
skill-about = Skills change how the assistant works in this chat. They never skip a tool approval.

# Spoken to screen readers (never shown) after the skill is removed.
skill-said-none = No skill chosen

# Spoken to screen readers (never shown) after a skill is chosen. { $name } is the skill's name.
skill-said-chosen = Skill { $name } chosen

# Chip in the message box showing the chat's skill. { $name } is the skill's name.
skill-chip = Skill: { $name }

# Chip in the message box when the chat's skill no longer exists (the chip has a dashed border). { $name } is the skill's name.
skill-chip-missing = Skill: { $name } · missing

# Screen-reader name of the chip's button. { $name } is the skill's name.
skill-chip-label = Skill: { $name }. Change skill

# Screen-reader name of the chip's button when the chat's skill no longer exists. { $name } is the skill's name.
skill-chip-label-missing = Skill: { $name }, missing. Change skill

# Screen-reader name of the chip's × button, which removes the skill. { $name } is the skill's name.
skill-remove-label = Remove skill { $name }

# Description of the chip for screen readers when the chat's skill no longer exists. { $name } is the skill's name.
skill-missing-help = The skill “{ $name }” chosen for this chat was removed or didn't load. Choose another skill or No skill.

# Description of the chip for screen readers. { $hasDescription } is "yes" when the skill has a description, "no" when it has none; { $description } is that description, as the skill wrote it.
skill-help = { $hasDescription ->
    [yes] { $description } Applies from the next answer. It never skips a tool approval.
   *[no] Applies from the next answer. It never skips a tool approval.
  }

### Messages and answers

# Screen-reader name of a message the person sent.
message-you-label = You

# Screen-reader name of an answer written by the AI model.
answer-label = AI answer

# Screen-reader name of an answer written by the AI model. { $model } is the model's name.
answer-label-from = AI answer from { $model }

# Label of the answer's divider note when the chat switched to another model. { $name } is the model's name.
switched-to = Switched this chat to { $name }.

# Spoken to screen readers (never shown) after the person shows another version of an answer. { $index } of { $count } is its place; { $model } is the model's name.
answer-version-said-model = Answer { $index } of { $count }, { $model }

# Spoken to screen readers (never shown) after the person shows another version of an answer. { $index } of { $count } is its place.
answer-version-said = Answer { $index } of { $count }

# Spoken to screen readers (never shown) after the person shows another version of their own message. { $index } of { $count } is its place.
version-said = Version { $index } of { $count }

# Error under an edited message when editing can't happen.
edit-unavailable = Editing isn't available here.

# Button in a note when an answer stopped at its token limit: opens where the limit is changed.
change-limit = Change limit

# Note under an answer that was cut off because it reached its length limit.
answer-length-limit = The answer hit the length limit.

# Note under an answer that stopped because the model used the most tool steps allowed.
answer-tool-steps-limit = Stopped after the maximum number of tool steps.

# Note under an answer the person stopped.
answer-stopped = Stopped

# Button: asks the model to answer again.
retry = Retry

# Button in a note when the model failed several times: opens the model choice.
choose-model-short = Choose model

# Button in that note: asks the model to answer again.
try-again = Try again

# Button in an error when the chat has become too long: starts a new chat and keeps this one.
start-new-chat = Start new chat

# Note under an answer that failed, when there is no more specific reason.
answer-failed = The answer failed.

# Note under an answer that was refused because the AI provider limits how many requests can be made.
answer-rate-limited = The provider is limiting requests.

# Screen-reader name and tooltip of a button under an answer: copies the answer's text.
copy-answer = Copy answer

# Short message after an answer's text was copied.
answer-copied = Answer copied

# Screen-reader name and tooltip of a button under an answer: reports the answer as a problem.
report-answer = Report this answer

# Small label under an answer naming the skill it was written with. { $name } is the skill's name.
answer-skill = Skill: { $name }

# Note when an answer failed because the model's context size (how much text it can read at once) is not known. { $name } is the model's name.
context-saved = Context size saved for { $name }.

# Screen-reader name of a button in that note. { $name } is the model's name.
context-set-label = Set context size for { $name } in Settings

# Button in that note: opens Settings where the context size is entered.
context-set = Set context size

# Label of the divider that marks where earlier messages were summarised for the model.
summary-label = Earlier messages summarised for the model

# Button on that divider: shows the summary word for word.
summary-show = Show summary

# Explanation under the divider once the summary is shown.
summary-help = The messages above are kept in full. The model reads this summary instead, so it may miss details from them. Mention a detail again if it matters.

# One line shown in place of a message the app sent to have the model repair an artifact. { $kind } is what the artifact is (page, app, diagram, image, document or code), { $n } of { $of } is the attempt. Write each kind as a whole sentence.
fix-auto = { $kind ->
    [page] Fixing a page error ({ $n } of { $of })…
    [app] Fixing an app error ({ $n } of { $of })…
    [diagram] Fixing a diagram error ({ $n } of { $of })…
    [image] Fixing an image error ({ $n } of { $of })…
    [document] Fixing a document error ({ $n } of { $of })…
   *[code] Fixing code error ({ $n } of { $of })…
  }

# The same line when the person asked for the repair. { $kind } is what the artifact is, as above.
fix-asked = { $kind ->
    [page] Asked to fix a page error
    [app] Asked to fix an app error
    [diagram] Asked to fix a diagram error
    [image] Asked to fix an image error
    [document] Asked to fix a document error
   *[code] Asked to fix code error
  }

# Summary of the folded report of that repair, which the person can open.
fix-details = Details

### The person's own messages: copying, editing, and the versions an edit keeps

# Screen-reader name and tooltip of a button under a message the person sent: copies its text.
user-copy = Copy message

# Short message after that text was copied.
user-copied = Message copied

# Error message when the text could not be copied.
user-copy-failed = Couldn't copy the message

# Screen-reader name and tooltip of a button under a message the person sent: turns it into a text field. Also the name of that text field.
user-edit = Edit message

# Why Edit is switched off while the AI model is still writing an answer. Shown as the button's tooltip.
edit-wait = Wait for the answer to finish

# Why Edit is switched off when the message already has as many versions as can be kept. { $max } is that number.
edit-full = This message has { $max } versions, the most it can keep. Edit an earlier one, or start a new chat.

# Screen-reader name and tooltip of the arrow that shows the version of the person's message before this one.
user-version-previous = Previous version

# Screen-reader name and tooltip of the arrow that shows the version of the person's message after this one.
user-version-next = Next version

# Why the version arrows (of a message or of an answer) are switched off while an answer is being written. Shown as their tooltip.
arrows-busy = Available when the answer finishes

# Place of the version shown, between the two arrows: "2 of 3". { $index } is the version shown, { $count } how many there are.
version-place = { $index } of { $count }

# Short label next to the version arrows: the person's message was continued on two devices at the same time, so there are two lines of it.
fork-label = Continued on two devices

# Tooltip of that label when the chat was continued on two devices. { $devices } is the list of their names.
fork-note-both = This chat was continued on { $devices } at the same time. Both are kept.

# Tooltip of that label when the chat was continued on more than two devices. { $devices } is the list of their names (it may end in "2 more").
fork-note-all = This chat was continued on { $devices } at the same time. All are kept.

# The end of that list of device names when there are more than three. { $shown } is how many are left out.
fork-more = { $shown } more

# Hint under the text field while editing, when versions are on. { $index } is the version of the message being edited.
edit-hint-versions = The answers after this message stay in version { $index }.

# Hint under the text field while editing, when versions are off: sending replaces everything that came after the message.
edit-hint-replace = Everything after this message will be replaced.

# Explains why versions are off while editing: one device is not yet up to date. { $name } is that device's name.
behind-one = Versions turn on once { $name } is updated.

# The same when more than one device is out of date. { $name } is one device's name, { $others } says how many others ("2 other devices").
behind-many = Versions turn on once { $name } and { $others } are updated.

# How many other devices are out of date. { $count } is the number, { $shown } the same number as text.
behind-others = { $count ->
    [one] { $shown } other device
   *[other] { $shown } other devices
  }

# Button next to that explanation: removes a device that is out of date from this account. { $name } is the device's name. The "…" means a window follows.
edit-remove-device = Remove { $name }…

# Button next to that explanation: opens the list of devices. The "…" means a window follows.
edit-manage-devices = Manage devices…

# Button while editing a message: stops editing and keeps the message as it was.
edit-cancel = Cancel

# Button while editing a message: sends the edited message.
edit-send = Send

# Error under the text field when the edited message could not be saved. { $reason } is why, already a sentence.
edit-save-failed = Couldn't save the edit. { $reason }

### The arrows between versions of an answer

# Screen-reader name of the group of arrows under an answer that has more than one version.
answer-versions-label = Answer versions

# The same name when the model of the version shown is known. { $model } is the model's name.
answer-versions-label-from = Answer versions. This one is from { $model }

# Screen-reader name and tooltip of the arrow that shows the answer before this one.
answer-version-previous = Previous answer

# Screen-reader name and tooltip of the arrow that shows the answer after this one.
answer-version-next = Next answer

### What sits under an answer: the model's notes, and what it did

# Title of the closed block that holds the AI model's own notes while it worked. Also the screen-reader name of the notes.
reasoning-title = Reasoning

# Short note beside that title: the notes are the model's own words and the app has not checked them.
reasoning-note = The model's notes, not checked

# Note inside the open block: the notes were too long and the first part was dropped.
reasoning-cut = The start of the notes is left out.

# Title of the closed block under a finished answer that lists what the model did (tools it used, files it made).
did-title = What it did

# Summary of what the model did, first part: how many tools it used. { $count } is the number, { $shown } the same as text.
did-tools = { $count ->
    [one] Used { $shown } tool
   *[other] Used { $shown } tools
  }

# The same when some of those tools failed. { $failed } is how many.
did-tools-failed = { $count ->
    [one] Used { $shown } tool ({ $failed } failed)
   *[other] Used { $shown } tools ({ $failed } failed)
  }

# Part of that summary: how many tool calls never ran (the person did not allow them, or the app refused them). { $shown } is the number.
did-not-run = { $shown } didn't run

# Part of that summary: the answer made a new document. { $title } is its title. The summary starts with a capital letter whichever part comes first.
did-made = made “{ $title }”

# Part of that summary: the answer changed a document. { $title } is its title, { $version } the number of the new version.
did-updated = updated “{ $title }” to v{ $version }

# One step in the opened list: the answer made a document. { $title } is its title.
did-step-made = Made “{ $title }”

# One step in the opened list: the answer changed a document. { $title } is its title, { $version } the number of the new version.
did-step-updated = Updated “{ $title }” to v{ $version }

# How a tool call ended, after its name and a dot: it worked.
step-done = done

# How a tool call ended: it failed.
step-failed = failed

# How a tool call ended: the person did not allow it.
step-declined = Not approved

# How a tool call ended: the app refused to run it.
step-refused = Didn't run

# How a tool call ended: the model's answer was cut off while it wrote the call.
step-cut-off = Cut off

# The end of a step line: a dot after the tool's name, then how it ended. { $status } is one of the messages above.
step-ended = { " · " }{ $status }

# The same when the call was tried again. { $count } is how many tries there were (two or more), { $shown } the same as text.
step-ended-tries = { " · " }{ $status } after { $count ->
    [one] { $shown } try
   *[other] { $shown } tries
  }

### While an answer is being written

# Status line while the app shortens earlier messages so they fit what the model can read.
run-summarising = Summarising earlier messages…

# Status line while a model is loading. { $model } is its name.
run-loading = Loading { $model }…

# Status line while the AI model thinks before it answers.
run-thinking = Thinking…

# Status line when nothing has arrived yet from the AI model.
run-waiting-model = Waiting for the model…

# Status line when the answer needs the person to allow or deny a tool call.
run-approval = Waiting for your approval…

# Short hint beside that status line: the buttons are further down.
run-approval-help = Allow or deny it below.

# Hint beside the status line: how long the answer has been going. { $wait } is a length of time such as "42 seconds".
run-so-far = { $wait } so far

# Hint beside the status line while the model reasons without showing its notes. { $count } is how many characters it has written, { $shown } the same as text. English uses the same words for one and many.
run-reasoned = { $count ->
    [one] Reasoned { $shown } characters so far
   *[other] Reasoned { $shown } characters so far
  }

# Hint beside the status line when nothing has arrived for a while. { $wait } is a length of time such as "42 seconds".
run-quiet = No response for { $wait }

# Spoken to screen readers (never shown) every half minute while nothing arrives. { $count } is the number of seconds, { $shown } the same as text. English uses the same words for one and many.
run-silence = { $count ->
    [one] No response for { $shown } seconds
   *[other] No response for { $shown } seconds
  }

# Status line while the model writes a tool call. { $doing } says what the tool does, for example "Searching the web".
stream-tool = { $doing }…

# Hint beside that line: how much of the call has been written. { $size } is a size such as "4.2 KB".
stream-writing = { $size } so far

# The same when nothing new has arrived for a while. { $wait } is a length of time.
stream-writing-quiet = { $size } so far · nothing new for { $wait }

# Hint beside the "Thinking…" line. { $count } is how many characters the model has written in its notes, { $shown } the same as text. English uses the same words for one and many.
stream-thinking = { $count ->
    [one] { $shown } characters so far
   *[other] { $shown } characters so far
  }

# The same when nothing new has arrived for a while. { $wait } is a length of time.
stream-thinking-quiet = { $count ->
    [one] { $shown } characters so far · nothing new for { $wait }
   *[other] { $shown } characters so far · nothing new for { $wait }
  }

# Hint beside the status line when the model has gone quiet. { $wait } is a length of time.
stream-quiet = Nothing new for { $wait }

# A length of time under a minute. { $count } is the number of seconds, { $shown } the same as text.
wait-seconds = { $count ->
    [one] { $shown } second
   *[other] { $shown } seconds
  }

# A length of time of a minute or more: "2 min 14 s". { $min } is the minutes and { $sec } the seconds, both as text.
wait-minutes = { $min } min { $sec } s

# A size under a kilobyte. { $count } is the number of bytes, { $shown } the same as text. English uses the same word for one and many.
size-bytes = { $count ->
    [one] { $shown } bytes
   *[other] { $shown } bytes
  }

# A size of a kilobyte or more, with one decimal: "4.2 KB". { $kb } is the number as text.
size-kb = { $kb } KB

### When the provider limits how many requests can be made

# Detail in that note: how much of the limit was used. { $used } of { $of } is the amount; both are numbers as text.
limit-used-requests = Used { $used } of { $of } requests.

# The same when the limit is counted in tokens (the pieces text is split into for the AI model).
limit-used-tokens = Used { $used } of { $of } tokens.

# Detail in that note when the amount is not known: the limit on how many requests can be made was reached.
limit-reached-requests = The request limit is reached.

# The same when the limit is on tokens.
limit-reached-tokens = The token limit is reached.

# Says when the limit lifts. { $time } is a time of day such as "14:02".
limit-resets-at = It resets at { $time }.

# Says that the provider did not tell when the limit lifts.
limit-resets-unknown = It doesn't say when it resets.

# The whole text of that note. { $message } is its first sentence, { $detail } the sentence with the amount (only when { $hasDetail } is "yes"), { $reset } the sentence about when it lifts.
limit-line = { $hasDetail ->
    [yes] { $message } { $detail } { $reset }
   *[no] { $message } { $reset }
  }

# Button in that note, when the chat has a different model now: sends the same message again.
limit-send-again = Send again

# Button in that note, switched off until the limit lifts. { $time } is a time of day such as "14:02".
limit-retry-at = Retry at { $time }

### Sources and search suggestions under an answer

# Shown while the list of sources of an answer is being fetched.
sources-loading = Loading sources…

# Error line under an answer: the list of sources could not be fetched. A "Try again" button follows.
sources-error = The sources for this answer couldn't be loaded.

# Name of the list of sources (the project's files and attached documents an answer was read from), read out by screen readers.
sources-label = Sources from the files

# Warning under an answer: some passages of the person's documents did not fit in what the model can read at once. { $count } is the number of passages, { $shown } the same as text.
sources-left-out = { $count ->
    [one] A passage of your documents didn't fit in what this model can read at once, so the answer didn't see it.
   *[other] { $shown } passages of your documents didn't fit in what this model can read at once, so the answer didn't see them.
  }

# Said under an answer when no passage in the project's files matched the question.
sources-empty = No passages in the files matched this question.

# Where a source is in its file when it is a single line: "line 12". { $line } is the line number as text.
source-line = line { $line }

# Where a source is in its file when it spans several lines: "lines 12–18". { $start } and { $end } are line numbers as text.
source-lines = lines { $start }–{ $end }

# Said under an answer when the project's files were not searched because the search model is not downloaded yet. It names the remedy: download it from the project's Files.
sources-keyword-only = The project's files weren't searched: project search needs its search model. Download it from the project's Files.

# Name of the list of web pages that a cloud model's own search cited, read out by screen readers.
web-sources-label = Web pages this answer cited

# Name of the button that opens a cited web page, read out by screen readers. { $host } is the page's host such as "example.com"; it is also the visible text of the button.
web-source-open = Open { $host }

# Name of the frame (and of the section around it) that shows Google's own search suggestions below an answer. "Google" stays as it is.
search-suggestions-label = Google search suggestions

# Said under an answer that Google Search grounded when Google sent no search suggestions with it.
search-suggestions-none = Google sent no search suggestions with this answer.

### Files the model made

# Name on a file card when the file has no name yet.
file-card-name-default = File

# Title of the error toast when saving a file failed and the system gave no reason.
file-save-failed = Couldn't save the file.

# Line on a file card: the model could not make the file.
file-card-failed = Couldn't make this file.

# Line on a file card: the file is gone and the chat no longer has it.
file-card-missing = This file is no longer here.

# Version mark on a file card, beside the file name: "v2" is the second version. { $n } is the version number as text. Keep it short.
file-card-version = v{ $n }

# Name of the icon-only Download button on a file card, read out by screen readers. { $name } is the file name such as "orders.csv".
file-card-download = Download { $name }

# Title of the question before saving a file that holds data from connected services. { $name } is the file name.
file-download-title = Download { $name }?

# Button of that question: saves the file.
file-download-confirm = Download

# Text of that question. { $services } is the names of the services the data came from, as a list such as "Gmail, Drive and Notion".
file-download-services = This file has data from { $services }. The saved file won't expire or be removed when you disconnect.

# Name of the list of file cards in a chat, read out by screen readers.
file-list-label = Files

### Files attached to a chat

# The size of an attached file under a kilobyte. { $n } is the number of bytes as text.
attach-size-b = { $n } B

# The size of an attached file from 1,000 bytes to a megabyte, with one decimal: "2.5 KB". { $n } is the number as text.
attach-size-kb = { $n } KB

# The size of an attached file from a megabyte to a gigabyte, with one decimal: "2.4 MB". { $n } is the number as text.
attach-size-mb = { $n } MB

# The size of an attached file of a gigabyte or more, with one decimal: "1.2 GB". { $n } is the number as text.
attach-size-gb = { $n } GB

# Tooltip and screen-reader text for an attached file that can't be read any more (it was moved or deleted).
attach-missing = This file can't be read any more. Remove it and attach it again.

# Heading above the list of files attached to the chat.
attach-heading = Files in this chat

# Help under that heading. { $withProvider } is "yes" when the chat's model runs with a provider, and then { $providerHelp } is the next message, which says what the provider gets; "no" when the model runs on this computer.
attach-help = { $withProvider ->
    [yes] Almend keeps a copy in this chat. Changes to the original file don't show here. { $providerHelp }
   *[no] Almend keeps a copy in this chat. Changes to the original file don't show here.
  }

# What a provider gets from the chat's attached files. { $provider } is the provider's name. { $kinds } is "data" (only data files such as tables), "documents" (only PDF or Word files) or "both".
attach-provider-help = { $kinds ->
    [data] { $provider } gets what the data tools compute from the tables to answer: column names, counts, totals, averages, smallest and largest values and the most common values, per group when a question asks, such as each customer's total. A narrow question can show single entries.
    [documents] { $provider } gets the passages of the documents that match each question, as text, or the whole text of a short document.
   *[both] { $provider } gets what the data tools compute from the tables to answer: column names, counts, totals, averages, smallest and largest values and the most common values, per group when a question asks, such as each customer's total. A narrow question can show single entries. { $provider } gets the passages of the documents that match each question, as text, or the whole text of a short document.
  }

# Screen-reader name of a picture a message was sent with, while its file name isn't known (it is no longer kept).
message-picture = Picture

# Screen-reader name of the list of pictures a message was sent with. { $count } is how many.
message-pictures = { $count ->
    [one] { $count } picture
   *[other] { $count } pictures
}

# Tooltip and screen-reader name of an attached picture, which is sent with the next message and then leaves the list. { $name } is the file name.
attach-next-message = { $name }, goes with your next message

# Name of the button that removes an attached file, read out by screen readers. { $name } is the file name.
attach-remove = Remove { $name }

# Button that closes a notice about attached files.
attach-dismiss = Dismiss

# One line of a notice about attached files: the file's name, then what the app says about it. { $name } is the file name; { $text } is the app's own note or reason, which is in English for now.
attach-file-line = { $name }: { $text }

# Why a picture was not attached: even after the app made it smaller, it is over the most a model can be sent. Follows "{ $name } wasn't attached:", so it starts in lower case.
attach-reason-picture-too-large = even made smaller, it's over 3.75 MB, the most a model can be sent.

# Notice when one file was not attached. { $name } is the file name, { $reason } the app's reason, in English for now.
attach-skipped-one = { $name } wasn't attached: { $reason }

# Lead-in of a notice when none of several files were attached; a list of "name: reason" lines follows. { $count } is the number of files, { $shown } the same number as text.
attach-skipped-all = { $count ->
    [one] { $shown } file wasn't attached:
   *[other] { $shown } files weren't attached:
  }

# Lead-in of a notice when some files were attached and others weren't; a list of "name: reason" lines follows. { $count } is the number not attached, { $shown } the same number as text, { $total } the number of files in the attempt as text.
attach-skipped-some = { $count ->
    [one] { $shown } of { $total } files wasn't attached:
   *[other] { $shown } of { $total } files weren't attached:
  }

# Last line of that list when it is cut short. { $count } is how many more files weren't attached, { $shown } the same number as text.
attach-skipped-more = and { $shown } more

# Name of the ⓘ button at the end of the attached files, and the title of the text it shows: what Almend keeps and what a provider gets.
attach-about = About attached files

### Blocks the model draws in a chat (charts, tables, buttons, forms)

# Line in a block's error box: the check of the block could not run. { $error } is the technical error text.
block-check-failed = The check failed: { $error }

# Heading of the box that says why a block could not be shown; the reasons are listed under it.
block-error-title = This block couldn’t be shown

# Name given to a chart that has no title of its own, used in its screen-reader description.
block-chart-default = Chart

# Description of a chart for screen readers. { $title } is the chart's title (or "Chart"), { $points } the list of its values such as "Q1 5, Q2 7 and Q3 9".
block-chart-label = { $title }: { $points }

# One value of a chart in that description: { $label } is its label, { $value } the value and { $unit } the unit or nothing, with no space between value and unit.
block-chart-point = { $label } { $value }{ $unit }

# One line of a chart's legend: "Q1: 5kg". { $label } is the label, { $value } the value, { $unit } the unit or nothing.
block-legend-point = { $label }: { $value }{ $unit }

# What a progress bar shows beside its label: "7 / 10 chapters". { $hasUnit } is "yes" when there is a unit; { $unit } is the unit.
block-progress-shown = { $hasUnit ->
    [yes] { $value } / { $max } { $unit }
   *[no] { $value } / { $max }
  }

# What a screen reader says for a progress bar: "7 of 10 chapters". { $hasUnit } is "yes" when there is a unit; { $unit } is the unit.
block-progress-spoken = { $hasUnit ->
    [yes] { $value } of { $max } { $unit }
   *[no] { $value } of { $max }
  }

# Mark shown after the person pressed a block's button or sent its form: it was sent.
block-sent = Sent

# Placeholder of a choice list in a form the model drew.
block-choose = Choose

# Text of a choice list in a form that has no options.
block-no-choices = No choices

# Name of a form the model drew that has no title, read out by screen readers.
block-form-default = Form

# Note under a form's fields: sending the form sends the answers to the chat's model.
block-form-note = This goes to the chat’s model.

# Line under a block of options after one was chosen: its words were sent as the person's message.
block-choices-sent = Sent as your message

# Read out by a screen reader before "Sent as your message". { $option } is the words of the option that was chosen.
block-choices-chose = You chose: { $option }.

# Name of the option that was chosen, in a block of options that was answered, read out by a screen reader (the other options are named by their words alone). { $option } is the words of the option.
block-choices-yours = { $option } (your choice)

# Line under a block of options that was answered when which option was chosen is no longer known (the message that was sent was removed).
block-choices-answered = Already answered.

# Shown under a block of options when sending the chosen option did not work. The options can be used again.
block-choices-failed = Couldn’t send your choice. Try again.

### Retrying an answer

# Name of the arrow beside Retry that opens the list of models to retry with.
retry-with-another = Retry with another model

# Heading of that list.
retry-with = Retry with

# Note under that heading when the answer before is kept as an earlier version.
retry-keeps-old = The answer before stays as an earlier version. The chat keeps its own model.

# Note under that heading when retrying replaces the answer and the chat switches to the model chosen.
retry-replaces = Replaces the answer. This chat switches to the model you choose.

# Mark beside the model that made this answer, in that list. It starts with a "·" that separates it from the model's name.
retry-this-model = · This answer's model

## The notices that say the answers come from an AI model (EU AI Act, Art. 50). A translation of either must be read and approved by a person who reads that language before it is used.

# The line under the message box that is always there. It tells the person that the answers come from the AI model they chose and can be wrong. It is also read out with the message box.
ai-disclosure = Answers come from the AI model you chose and can be wrong. Check important facts.

# The notice shown once, the first time Almend starts, until the person dismisses it. "AI models you choose" means a model running on this computer or one from a provider the person adds a key for. The same sentence begins the first line of the tour (the message start-help of the tour catalogue): keep the two the same.
ai-first-run-notice = Almend lets you chat with AI models you choose: one running on this computer, or a provider you add a key for. Their answers can be wrong or made up, so check anything important.

# The line under the card of an artifact that runs code, written by the app from the result of testing the latest version.
artifact-result-passed = Tested: runs without errors.
# { $first } is the first error in one line, without its final full stop.
artifact-result-failed = Not working yet: { $first }.
# Also what shows where the test tool is off.
artifact-result-untested = Not tested.

## Projects: the list of projects, a new project, a project's home with its chats, and its settings (name, instructions, files).
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("projects") by ProjectsPage.tsx, ProjectView.tsx, ProjectHome.tsx and projectText.ts.
## A project keeps related chats together, with files and instructions that apply to every chat in it.

### The list of projects

# Title of the page that lists every project.
projects-title = Projects

# Button that starts a new project (the page's heading and the empty page use it too).
projects-new = New project

# Read out while the list loads. Not shown.
projects-loading = Loading projects

# Shown when the list of projects could not be read. { $reason } is the cause, written by the system; it follows after a space.
projects-load-error = Couldn't load projects. { $reason }

# Button next to an error that tries again.
projects-retry = Retry

# Title shown when there is no project yet.
projects-empty-title = No projects yet

# What a project is. Shown on the empty page and under the title of the page for a new project.
projects-what = A project keeps related chats together, with files and instructions that apply to every chat in it.

# Label of the search field.
projects-search-label = Search projects

# What the search looks in: the project's name or the instructions written for it.
projects-search-placeholder = Name or instructions

# Label of the menu that picks the order of the list.
projects-sort-label = Sort by

# One choice of that menu: the project used most recently comes first.
projects-sort-recent = Recent activity

# One choice of that menu: alphabetical.
projects-sort-name = Name

# One choice of that menu: the project made most recently comes first.
projects-sort-created = Date created

# How many projects there are. { $count } is the number, { $shown } the same as text.
projects-count = { $count ->
    [one] { $shown } project
   *[other] { $shown } projects
  }

# While searching: how many projects match out of how many there are. { $matching } is the number of matches as text, { $count } the total, { $shown } the total as text.
projects-count-found = { $matching } of { $count ->
    [one] { $shown } project
   *[other] { $shown } projects
  }

# Title shown when a search finds nothing. { $query } is what the person typed, shown between quotation marks: keep the marks and write them as the language does.
projects-no-match = No projects match “{ $query }”

# Button that empties the search field.
projects-clear-search = Clear search

# Help under that title.
projects-no-match-help = Try part of a name, or a word from the instructions.

# Name of the list of projects that match a search. Read out, not shown.
projects-matching = Matching projects

# Heading of the group of projects the person pinned to the sidebar.
projects-pinned = Pinned

# Shown under that heading when no project is pinned.
projects-nothing-pinned = Nothing pinned. Pin a project to keep it in the sidebar.

# Heading of the group of projects that are not pinned.
projects-other = Other projects

# Read out (not shown) after a project was pinned. { $name } is the project's name: do not translate it.
projects-pinned-note = Pinned { $name }

# Read out (not shown) after a project or a chat was unpinned. { $name } is its name: do not translate it.
projects-unpinned-note = Unpinned { $name }

### A row of the list

# How many chats a project has. { $count } is the number, { $shown } the same as text.
projects-count-chats = { $count ->
    [one] { $shown } chat
   *[other] { $shown } chats
  }

# How many files a project has. { $count } is the number, { $shown } the same as text.
projects-count-files = { $count ->
    [one] { $shown } file
   *[other] { $shown } files
  }

# The line under a project's name. { $chats } and { $files } are the two counts above, { $when } says when the project was last used (for example "today", "yesterday", "3 days ago" or a date).
projects-row-line = { $chats } · { $files } · Active { $when }

# Name of the button that pins or unpins a project to the sidebar. { $name } is the project's name: do not translate it.
projects-pin-label = Pin { $name }

# Name of the menu on a project's row. { $name } is the project's name, shown between quotation marks.
projects-more-actions = More actions for “{ $name }”

# Menu item that opens the project's settings.
projects-menu-settings = Project settings

# Said when the settings could not be opened.
projects-menu-settings-failed = Couldn't open the project

# Menu item that deletes the project.
projects-menu-delete = Delete project

# Said when the project could not be deleted.
projects-menu-delete-failed = Couldn't delete the project

### When

# Part of a sentence such as "Active today": a day, said the way a person says it.
projects-when-today = today

# Part of a sentence such as "Active yesterday".
projects-when-yesterday = yesterday

# Part of a sentence such as "Active 3 days ago". { $count } is the number of days (two or more), { $shown } the same as text.
projects-when-days = { $count ->
    [one] { $shown } day ago
   *[other] { $shown } days ago
  }

### A new project

# Label of the field for a project's name (a new project and its settings).
projects-name-label = Name

# Shown when the name is empty.
projects-name-missing = Enter a name for the project.

# Button that makes the project.
projects-create = Create project

### A project's home

# Button that pins the project to the sidebar.
projects-pin-to-sidebar = Pin to sidebar

# Button that opens the settings of the project.
projects-settings-button = Project settings

# Shown when the project has no chat yet.
projects-no-chats = No chats yet. Type above to start the first one. It gets this project's instructions and files, and it shows up here.

# Heading of the chats the person pinned.
projects-chats-pinned = Pinned

# Heading of the other chats when some are pinned.
projects-chats-recent = Recent

# Heading of the chats when none are pinned.
projects-chats-all = Chats

# Button that shows every chat of the project. { $count } is the number of chats, { $shown } the same as text.
projects-show-all = Show all { $count ->
    [one] { $shown } chat
   *[other] { $shown } chats
  }

# Button that shows only the first few chats again.
projects-show-fewer = Show fewer chats

# Heading of the box that sums up the project.
projects-summary-title = Project

# Heading of the line about the instructions.
projects-summary-instructions = Instructions

# Said when the project has no instructions.
projects-instructions-none = Not set

# Button that adds the first instructions.
projects-add-instructions = Add instructions

# Button that edits the instructions.
projects-edit-instructions = Edit instructions

# Heading of the line about the files.
projects-summary-files = Files

# Said when the project has no file.
projects-files-none = No files yet

# Said when the list of files could not be read.
projects-summary-failed = Couldn't load

# Said while the files and definitions are read.
projects-summary-loading = Loading…

# The files of the project: how many, and their size together. { $count } is the number of files, { $shown } the same as text, { $size } the total size, already written with its unit.
projects-files-summary = { $count ->
    [one] { $shown } file
   *[other] { $shown } files
  } · { $size }

# Button that adds the first files.
projects-add-files-first = Add files

# Button that manages the files.
projects-manage-files = Manage files

# Heading of the line about the definitions (the terms, metrics and joins a project defines).
projects-summary-definitions = Definitions

# Said when the project has no definition.
projects-definitions-none = None yet

# How many terms a project defines. { $count } is the number, { $shown } the same as text.
projects-count-terms = { $count ->
    [one] { $shown } term
   *[other] { $shown } terms
  }

# How many metrics a project defines. { $count } is the number, { $shown } the same as text.
projects-count-metrics = { $count ->
    [one] { $shown } metric
   *[other] { $shown } metrics
  }

# How many joins (a way to link two tables) a project defines. { $count } is the number, { $shown } the same as text.
projects-count-joins = { $count ->
    [one] { $shown } join
   *[other] { $shown } joins
  }

# How many of those definitions are drafts, not yet confirmed. { $count } is the number, { $shown } the same as text.
projects-count-drafts = { $count ->
    [one] { $shown } draft
   *[other] { $shown } drafts
  }

# Button that adds the first definitions.
projects-add-definitions = Add definitions

# Button that manages the definitions.
projects-manage-definitions = Manage definitions

# Name of the box where a chat in the project is started. Read out, not shown.
projects-message-label = Message

# Text in the box when a model is available. { $name } is the project's name: do not translate it.
projects-composer-placeholder = Start a chat in { $name }

# Text in the box when no model is available.
projects-composer-no-model = Connect a model to start chatting

# Hint under the box.
projects-composer-hint = A chat started here gets this project's instructions and files.

# Name of the button that sends the message.
projects-send = Send message

# Button that opens the place where a model is connected.
projects-connect-model = Connect a model

# Name of the field where a chat is renamed.
projects-chat-name-label = Chat name

# Shown when the new name of a chat is empty or too long. { $max } is the most characters a name may have.
projects-chat-name-invalid = A chat name is 1–{ $max } characters.

# Shown when a chat could not be renamed. { $reason } is the cause, written by the system.
projects-chat-rename-error = Couldn't rename the chat. { $reason }

# Name of the menu on a chat. { $title } is the chat's title, shown between quotation marks.
projects-chat-more-actions = More actions for “{ $title }”

# Menu item that pins a chat to the top of the project.
projects-chat-pin = Pin chat

# Menu item that takes a chat off the top of the project.
projects-chat-unpin = Unpin chat

# Said when a chat could not be pinned.
projects-chat-pin-failed = Couldn't pin the chat

# Said when a chat could not be unpinned.
projects-chat-unpin-failed = Couldn't unpin the chat

# Menu item that renames a chat.
projects-chat-rename = Rename

# Said when a chat could not be renamed.
projects-chat-rename-failed = Couldn't rename the chat

# Menu item that takes a chat out of the project; the chat itself stays.
projects-chat-remove = Remove from project

# Said when a chat could not be taken out of the project.
projects-chat-remove-failed = Couldn't move the chat

# Menu item that deletes a chat.
projects-chat-delete = Delete

# Said when a chat could not be deleted.
projects-chat-delete-failed = Couldn't delete the chat

### A project's settings

# Title of the settings page of a project.
projects-settings-title = Project settings

# Heading of the card with the name and the instructions.
projects-details = Details

# Label of the field for the instructions every chat of the project gets.
projects-instructions-label = Instructions

# An example in the empty instructions field.
projects-instructions-example = For example: Answer in British English and cite the files you use.

# Help under the instructions field. { $used } and { $max } are numbers already written with thousands separators.
projects-instructions-count = Sent with every chat in this project. { $used } of { $max } characters.

# Shown when the instructions are too long. { $max } is the most characters, already written with thousands separators.
projects-instructions-too-long = Instructions can be at most { $max } characters.

# A notice that appears for a moment after the project was saved.
projects-saved-toast = Project saved

# Shown when the project could not be saved. { $reason } is the cause, written by the system.
projects-save-error = Couldn't save the project. { $reason }

# Said next to the Save button while there are changes that are not saved.
projects-unsaved = Unsaved changes

# Button that saves the name and the instructions.
projects-save = Save changes

# Warning above the button that deletes the project.
projects-delete-warning = Deleting the project also deletes its chats and files. You can undo it until Almend restarts.

# Button that deletes the project.
projects-delete = Delete project

# Title of the question asked when the person leaves with unsaved changes.
projects-leave-title = Leave without saving?

# Button of that question: leave and lose the changes.
projects-leave-discard = Discard changes

# Button of that question: stay and keep editing.
projects-leave-keep = Keep editing

# Text of that question.
projects-leave-text = Your changes to the name and instructions aren't saved yet.

### The files of a project

# Heading of the card with the project's files.
projects-files-title = Files

# Button that opens the window for choosing files to add.
projects-files-add = Add files

# Help under the heading: what happens to a file that is added. "50 MB" is the largest size of one file.
projects-files-help = Almend keeps a copy on this computer, so moving or changing the original doesn't affect it. Up to 50 MB per file.

# A notice after one file was added. { $name } is the file's name, shown between quotation marks.
projects-files-added-one = Added “{ $name }”

# A notice after several files were added. { $count } is the number (two or more), { $shown } the same as text.
projects-files-added-many = { $count ->
    [one] Added { $shown } file
   *[other] Added { $shown } files
  }

# A notice when files could not be added. { $reason } is the cause, written by the system.
projects-files-add-error = Couldn't add files. { $reason }

# Said above the list of files that were not added. { $count } is how many, { $shown } the same as text.
projects-files-skipped = { $count ->
    [one] { $shown } file wasn't added:
   *[other] { $shown } files weren't added:
  }

# Shown when the app could not check which of a project's files are left out of search. { $reason } is the cause, written by the system.
projects-files-unsearchable-error = Couldn't check which files can't be searched. { $reason }

# Said above the list of files left out of search because they look like they hold a key, token or password. { $count } is how many, { $shown } the same as text.
projects-files-unsearchable = { $count ->
    [one] { $shown } file isn't searchable: it looks like it holds a key, token or password.
   *[other] { $shown } files aren't searchable: they look like they hold a key, token or password.
  }

# One file that was not added, with the reason. { $name } is the file's name, { $reason } why it was skipped.
projects-files-skipped-item = { $name }: { $reason }

# Read out while the files load. Not shown.
projects-files-loading = Loading files

# Shown when the files could not be read. { $reason } is the cause, written by the system.
projects-files-load-error = Couldn't load the files. { $reason }

# Shown when the project has no file.
projects-files-empty = No files yet.

# Name of the button that removes a file. { $name } is the file's name, shown between quotation marks.
projects-files-remove = Remove “{ $name }”

# A notice after a file was removed, with a button to undo it. { $name } is the file's name, shown between quotation marks.
projects-files-removed = Removed “{ $name }”

# Button in that notice that brings the file back.
projects-files-undo = Undo

# A notice when a file could not be removed. { $reason } is the cause, written by the system.
projects-files-remove-error = Couldn't remove the file. { $reason }

# A notice when a file could not be brought back. { $reason } is the cause, written by the system.
projects-files-restore-error = Couldn't restore the file. { $reason }

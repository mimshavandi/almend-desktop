## The sidebar: navigation, the lists of chats, pinned items and add-on views.
## English is the source; every other language is translated from this file (ADR-0048).
## Components/Sidebar.tsx reads these through useT("sidebar").

# Screen-reader name of the sidebar, a navigation landmark. One word; never shown.
sidebar-label = Chats

# Button, top of the sidebar: starts a new chat. A keyboard shortcut is shown after it, so keep it short.
new-chat = New chat

# Button, sidebar: starts a chat that is not saved. Short.
incognito-chat = Incognito chat

# Button, sidebar: opens the search window. A keyboard shortcut is shown after it. Short.
search = Search

# Button, sidebar: opens the page that lists projects. A project keeps related chats, instructions and files together. Short.
projects = Projects

# Button, sidebar: opens the page that lists artifacts (pages, diagrams and documents the assistant made). Short.
artifacts = Artifacts

# Heading of the list of pinned chats and projects, which stay at the top of the sidebar.
pinned-heading = Pinned

# Heading of the list of the latest chats.
recent-heading = Recent

# Heading of the list of add-on views (screens that add-ons provide).
addons-heading = Add-ons

# Button, bottom of the sidebar: opens Settings. A keyboard shortcut is shown after it. Short.
settings = Settings

# Button next to an error message in the sidebar: tries loading the list again.
retry = Retry

# Error shown in the pinned list when the projects could not be loaded. { $reason } is the reason, already a sentence (it may be in English).
projects-load-failed = Couldn't load projects. { $reason }

# Error shown in the Recent list when the chats could not be loaded. { $reason } is the reason, already a sentence (it may be in English).
chats-load-failed = Couldn't load chats. { $reason }

# Screen-reader text while the list of chats is loading. Never shown.
chats-loading = Loading chats

# Title of the empty list of chats.
no-chats-title = No chats yet

# Text under the title of the empty list: reassures the person that chats are stored only on their computer.
no-chats-text = Your conversations stay on this computer.

# Spoken to screen readers (never shown) after a chat is pinned. { $title } is the chat's title.
pinned-said = Pinned { $title }

# Spoken to screen readers (never shown) after a chat is unpinned. { $title } is the chat's title.
unpinned-said = Unpinned { $title }

# Tooltip of an add-on view in the sidebar. { $title } is the view's name, { $addon } the add-on's name.
addon-view-tip = { $title }, from { $addon }

# Spoken before a chat's title in the list (never shown) when the chat is incognito. The space at the end is on purpose: the title follows.
incognito-prefix = { "Incognito chat: " }

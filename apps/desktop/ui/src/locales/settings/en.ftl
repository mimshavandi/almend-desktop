## Settings: the page with the section list on the left (General, Models and Providers, About), the words around it, and what it says when something fails.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("settings") by SettingsView.tsx. The other pages in the section list (Voice, Tools, Activity, Performance, Skills, Memory, Devices, Plan, Add-ons) have their own text.
## A reason after a sentence ({ $reason }) is written by the system, so it can be in English for now; it follows after a space.

### The section list

# A page of Settings, in the list on the left and as the page's heading. Short.
settings-section-general = General

# A page of Settings, in the list on the left and as the page's heading. Short. The AI models: the ones on this computer, model servers and providers.
settings-section-models = Models

# A page of Settings, in the list on the left and as the page's heading. Short. Speaking to Almend and having it read answers aloud.
settings-section-voice = Voice

# A page of Settings, in the list on the left and as the page's heading. Short. The tools an AI model can use (tool servers).
settings-section-tools = Tools

# A page of Settings, in the list on the left and as the page's heading. Short. The list of what the tools did.
settings-section-activity = Activity

# A page of Settings, in the list on the left and as the page's heading. Short. How fast the computer runs the models.
settings-section-performance = Performance

# A page of Settings, in the list on the left and as the page's heading. Short.
settings-section-skills = Skills

# A page of Settings, in the list on the left and as the page's heading. Short. What Almend remembers between chats.
settings-section-memory = Memory

# A page of Settings, in the list on the left and as the page's heading. Short. The other computers and phones that share the chats.
settings-section-devices = Devices

# A page of Settings, in the list on the left and as the page's heading. Short. The paid plan.
settings-section-plan = Plan

# A page of Settings, in the list on the left and as the page's heading. Short. Add-ons are small programs that add something to Almend.
settings-section-addons = Add-ons

# A page of Settings, in the list on the left and as the page's heading. Short. What this version is, how it updates, and where the data goes.
settings-section-about = About

# Name of the list of pages of Settings, for a screen reader.
settings-nav-label = Settings sections

# Name of the list of pages of Settings on a narrow window, where it is a drop-down list, for a screen reader.
settings-section-select-label = Settings section

# Toast when Almend could not find out whether this version has add-ons. { $reason } says why.
settings-addons-check-failed = Couldn't check for add-ons. { $reason }

# Button that tries again. Short.
settings-retry = Retry

### Models

# Name of the loading placeholder while the list of models is read, for a screen reader.
settings-models-loading = Loading models

# Message when the list of models could not be read. { $reason } says why. It has a Retry button.
settings-models-load-failed = Couldn't load your models. { $reason }

# Name of the three tabs of the Models page, for a screen reader.
settings-tabs-label = Where models come from

# Tab: models that run on this computer.
settings-tab-device = On this device

# Tab: models on a server the person runs or uses (a model server).
settings-tab-servers = Model servers

# Tab: companies that provide models for a key (a provider).
settings-tab-providers = Providers

# Toast when the list of models could not be read again after a download finished. { $reason } says why.
settings-refresh-failed = Couldn't refresh the model list. { $reason }

# Note under the models on this computer. { $folder } is the folder, written as a path.
settings-models-folder = Downloaded models are stored in { $folder }

# Heading of a card that is only in a version made for developers.
settings-dev-title = Development

# Name of a pretend model that only a developer's version has.
settings-dev-model = Dev fake model

# Help under settings-dev-model.
settings-dev-model-help = Streams a canned reply so the app works without a real model. Development builds only.

# Badge: the pretend model is ready to use. Short.
settings-dev-ready = Ready

# Heading of the card for new chats.
settings-new-chats-title = New chats

# Label of the choice of how much a model thinks before it answers, for chats that are started from now on.
settings-thinking-label = Thinking level for new chats

# Help under settings-thinking-label. Auto is the choice named settings-thinking-auto.
settings-thinking-help = How much the model thinks before it answers. Each chat can change it. A chat on a model without the level uses Auto.

# The choice that lets the model decide how much it thinks. Short. Shown when no level is chosen.
settings-thinking-auto = Auto

# Toast after the thinking level for new chats was saved.
settings-thinking-saved = Thinking level for new chats saved

# Toast when the thinking level for new chats could not be saved. { $reason } says why.
settings-thinking-save-failed = Couldn't save thinking level for new chats. { $reason }

### The keychain (where the computer keeps passwords)

# Message while Almend waits for the computer's password store to say which keys are saved.
settings-keychain-checking = Checking your system keychain for saved keys…

# Warning after the password store has not answered for a while. Retry is the button next to it.
settings-keychain-slow = Your system keychain is locked or not answering, so Almend can't tell which API keys are saved. If it asked for a password, answer it, then choose Retry.

# The password store's message ({ $message }, written by the system), followed by why trying again failed ({ $reason }).
settings-keychain-with-reason = { $message } { $reason }

### Providers (companies whose models are used with a key the person pastes)

# Badge in a provider's row: a key is saved. Short.
settings-key-saved-badge = Key saved

# Badge in a provider's row: no key is saved. Short.
settings-key-none-badge = No key

# Badge in a provider's row: the password store did not say whether a key is saved. Short.
settings-key-unknown-badge = Can't tell

# Tooltip of settings-key-unknown-badge. The message it points to is above the list of providers.
settings-key-unknown-hint = Can't tell whether a key is saved: see the keychain message above this list.

# Heading of the list of providers.
settings-providers-title = Providers

# Button that adds a provider, and the heading of the window it opens.
settings-add-provider = Add provider

# Help under the heading of the providers. { $store } is where the keys are kept (written by the system); { $search } is a sentence about a model's own web search that is also used in Privacy.
settings-providers-intro = Bring your own key. Keys are never shown again after you save them. Storage: { $store }. Messages in chats that use a provider's models are sent to that provider under your account with them. { $search }

# Message when the list of free plans could not be read. { $reason } says why.
settings-presets-failed = Couldn't load the free plans, so what each provider does with your data isn't shown. { $reason }

# Heading of the empty list of providers.
settings-providers-empty-title = No providers yet

# Text of the empty list of providers. A free plan is a provider's plan that costs nothing.
settings-providers-empty-text = Start from a free plan, or add a key for a provider you use.

# Under a provider's name: how many models it has. { $count } is the number, { $shown } the same number as text.
settings-provider-models =
    { $count ->
        [one] 1 model
       *[other] { $shown } models
    }

# Under a provider's name when it has a free plan: that, and how many models it has. { $count } is the number, { $shown } the same number as text.
settings-provider-free-models =
    { $count ->
        [one] Free plan · 1 model
       *[other] Free plan · { $shown } models
    }

# Under a provider's name while its list of models is being read. { $name } is the provider.
settings-provider-listing = Listing { $name }'s models…

# Name of the button that changes the key of a provider that has one, and the heading of its window. { $name } is the provider.
settings-key-replace = Replace key for { $name }

# Name of the button that adds the key of a provider that has none, and the heading of its window. { $name } is the provider.
settings-key-set = Set key for { $name }

# Name of the button that checks that a provider's key works. { $name } is the provider.
settings-key-test = Test { $name }

# Name of the button that reads a provider's list of models again. { $name } is the provider.
settings-models-refresh = Refresh { $name }'s models

# Name of the button that shows a provider's models, and the heading of its window. { $name } is the provider.
settings-models-of = Models of { $name }

# Name of the button that shows what a provider does with the data it is sent, and its terms. { $name } is the provider.
settings-terms-of = Data use and terms of { $name }

# Heading of the window that shows what a provider does with the data it is sent, and its terms. { $name } is the provider.
settings-terms-title = { $name }: data use and terms

# Name of the button that removes a provider's key. { $name } is the provider.
settings-key-remove = Remove key for { $name }

# Description of the window that adds a provider from its free plan.
settings-add-provider-description = Providers with a free plan. You paste your own key; it's saved in your system keychain. Each says what the provider does with what you send, from its own terms.

# Toast after a provider's key was checked and works. { $name } is the provider; { $count } is how many models it lists, { $shown } the same number as text.
settings-key-test-ok =
    Works: { $name } lists { $count ->
        [one] 1 model
       *[other] { $shown } models
    }.

# Toast when a provider did not accept a check or a refresh. { $name } is the provider; { $reason } is what it said (written by the system).
settings-provider-failed = { $name }: { $reason }

# Toast after a provider's list of models was read again. { $name } is the provider.
settings-models-up-to-date = { $name }'s models are up to date.

# Toast after a provider's key was removed. It has an Undo button (settings-key-undo). { $name } is the provider.
settings-key-removed = { $name } key removed

# Button in the toast settings-key-removed that puts the key back. Short.
settings-key-undo = Undo

# Toast after a removed key was put back. { $name } is the provider.
settings-key-restored = { $name } key restored

# Toast when a key could not be removed. { $reason } says why.
settings-key-remove-failed = Couldn't remove the key. { $reason }

# Badge in the window about a provider's terms: what it does with the data depends on where the person is.
settings-terms-region-badge = Depends on your region

# Help next to settings-terms-region-badge. The EEA is the European Economic Area.
settings-terms-region-detail = Used for training and read by people, unless you're in the EEA, Switzerland or the UK.

# Line in the window about a provider's terms: when its terms were last checked. { $date } is the date, written by the screen.
settings-terms-checked = Checked { $date }

# Button that opens a provider's terms in the browser. Short.
settings-terms-link = Their terms

# Name of settings-terms-link for a screen reader. { $name } is the provider.
settings-terms-link-label = { $name }'s terms (opens in your browser)

# Name of the form that saves a provider's key, for a screen reader. { $name } is the provider.
settings-key-form-label = { $name } API key

# Placeholder of the field for a provider's key when one is already saved.
settings-key-placeholder-replace = Paste a new key to replace it

# Placeholder of the field for a provider's key when none is saved.
settings-key-placeholder-new = Paste API key

# Help under the key field: a key is saved.
settings-key-help-saved = Key saved.

# Help under the key field: no key is saved.
settings-key-help-none = No key yet.

# Help under the key field: the password store did not say whether a key is saved. Providers is the tab named settings-tab-providers.
settings-key-help-unknown = Can't tell whether a key is saved: see the keychain message on the Providers page.

# Error under the key field when it is empty.
settings-key-paste-first = Paste the key first.

# Error when a key is saved before the person said where they are (the provider's terms depend on it).
settings-key-say-region = Say where you are first.

# Button that saves the key. Short.
settings-key-save = Save key

# Button that saves the key after a warning about what the provider does with the data. Short.
settings-key-use-anyway = Use it anyway

# Button that goes back from the warning without saving. Short.
settings-key-back = Back

# Toast after a provider's key was saved. { $name } is the provider.
settings-key-saved = { $name } key saved

### About

# Heading of the card about this version of Almend.
settings-about-version-title = Version

# Name of the program with its version. { $version } is the number, such as 1.2.3.
settings-about-desktop = Desktop { $version }

# Under the version of a build made for people to try before release, with the commit it was made from. { $commit } is a short code.
settings-about-preview-commit = Preview build (unsigned), commit { $commit }

# Under the version of a build made for people to try before release.
settings-about-preview = Preview build (unsigned)

# Under the version: the kind of build ({ $channel }, a word such as beta) and the commit it was made from ({ $commit }, a short code).
settings-about-channel-commit = { $channel }, commit { $commit }

# Under the version when only the commit is known. { $commit } is a short code.
settings-about-commit = commit { $commit }

# Under the version: a warning that answers can be wrong.
settings-about-answers = Answers come from the AI model you choose, on this computer or from a provider you add a key for. Almend doesn't check them: they can be wrong or made up, so verify anything important.

# Heading of the card about the person's data.
settings-privacy-title = Privacy

# For a screen reader, after the heading Privacy: how many calls wait for the person's answer (calls of a tool, in the list named Activity). { $count } is the number, { $shown } the same number as text.
settings-privacy-waiting =
    { $count ->
        [one] { $shown } activity row needs your answer
       *[other] { $shown } activity rows need your answer
    }

# Statement under the heading Privacy. Almend is the program's name.
settings-privacy-no-data = Almend collects no usage data. There is no Almend account and no Almend server.

# Heading of the list of places the data goes to.
settings-data-title = Where your data goes

# Name of a place the data is kept: this computer.
settings-data-local-title = On this computer

# What is kept on this computer. { $folder } is the folder, written as a path.
settings-data-local-in-folder = Chats and settings are stored in { $folder }. Provider keys and sign-ins are kept in your system keychain. Local models answer without sending anything off this computer.

# What is kept on this computer, when the folder is not known.
settings-data-local-no-folder = Chats and settings are stored in the app data folder. Provider keys and sign-ins are kept in your system keychain. Local models answer without sending anything off this computer.

# Name of a place the data goes to: the companies whose models the person uses with their own key.
settings-data-providers-title = Model providers you add a key for

# What goes to a provider. { $details } is three more sentences, written in the privacy text of the app and kept the same everywhere.
settings-data-providers-text = Messages in chats that use a provider's models are sent to that provider under your account with them, and their terms apply. { $details }

# Name of a place the data goes to: Hugging Face, the website models are downloaded from. A company's name.
settings-data-hf-title = Hugging Face

# What goes to Hugging Face.
settings-data-hf-text = Downloading a model fetches it from Hugging Face. Your chats are never sent there.

# Name of a place the data goes to: the tool servers (MCP is the name of the standard they follow).
settings-data-tools-title = Tool servers (MCP)

# What goes to a tool server.
settings-data-tools-text = A tool server you add receives what its tools are asked to do, which can include text from your chat. Read-only tools run without asking. Tools that change something ask for your approval first, unless you allowed that tool for the chat.

# Name of a place the data goes to: GitHub, where updates are looked up. Only in a version that updates itself.
settings-data-github-title = GitHub, for updates

# What goes to GitHub.
settings-data-github-text = When you select Check for updates, once when Almend starts if you turned that on, and the download after you confirm an update. Nothing else is sent.

# Heading of the card with the ways to get help and the legal texts.
settings-help-title = Help and legal

# Button that opens a form to report a problem, in the browser.
settings-help-report = Report a problem

# Help next to settings-help-report. The flag is a button under each answer.
settings-help-report-text = A form on GitHub with the app version and your operating system filled in. Nothing from your chats is sent. To report an answer, use the flag under it.

# Toast after the form to report a problem was opened.
settings-help-report-opened = Opened the report form in your browser

# Button that opens the folder with the app's log files.
settings-help-log = Open log folder

# Help next to settings-help-log.
settings-help-log-text = The app's log on this computer: which model calls failed and why, never your chats, files or keys. If a report asks for it, attach the newest file.

# Toast when the log folder could not be opened. { $reason } says why.
settings-help-log-failed = Couldn't open the log folder. { $reason }

# Button that opens the privacy policy in the browser.
settings-help-privacy = Privacy policy

# Help next to settings-help-privacy. almend.ai is a website's name, written as it is.
settings-help-privacy-text = What Almend does with your data, on almend.ai.

# Button that opens the accessibility statement in the browser.
settings-help-accessibility = Accessibility

# Help next to settings-help-accessibility. almend.ai is a website's name, written as it is.
settings-help-accessibility-text = How accessible Almend is and how to report a barrier, on almend.ai.

# Line under the buttons that open pages.
settings-help-asks = Almend asks before it opens a page in your browser.

# Toast when a page could not be opened. { $reason } says why.
settings-help-open-failed = Couldn't open the page. { $reason }

### Delete local data

# Heading of the card that deletes everything Almend stored on this computer.
settings-delete-title = Delete local data

# Text of that card.
settings-delete-explain = Chats, projects, settings, tool history, downloaded models, and the keys and sign-ins Almend saved in your keychain, and the key that opens them. You can't undo this.

# Button that opens the question whether to delete everything.
settings-delete-button = Delete all local data

# Heading of the question whether to delete everything.
settings-delete-confirm-title = Delete all local data?

# Button that deletes everything. It is red. Short.
settings-delete-confirm = Delete all data

# First line of the question: what follows is a list.
settings-delete-intro = This deletes from this computer:

# Toast when the counts of what is stored could not be read. { $reason } says why.
settings-delete-check-failed = Couldn't check what is stored. { $reason }

# Toast after everything was deleted.
settings-delete-done = All local data deleted

# First item of the list, with the counts. { $place } is "folder" when the database's folder is known ({ $folder } is the folder) and "none" when it is not. { $chats } and { $artifacts } are the numbers; { $chatsShown } and { $artifactsShown } the same numbers as text. A whitespace at the start of a variant is written { " " } because the first space of a variant would be dropped.
settings-delete-database-counted =
    The database{ $place ->
        [folder] { " " }in { $folder }
       *[none] { "" }
    }: { $chats ->
        [one] 1 chat
       *[other] { $chatsShown } chats
    } (and recently deleted ones), { $artifacts ->
        [one] 1 artifact
       *[other] { $artifactsShown } artifacts
    }, settings and tool history

# First item of the list, before the counts are known. { $place } is "folder" when the database's folder is known ({ $folder } is the folder) and "none" when it is not.
settings-delete-database-uncounted =
    The database{ $place ->
        [folder] { " " }in { $folder }
       *[none] { "" }
    }: every chat (and recently deleted ones), their artifacts, settings and tool history

# Second item of the list, with the number of projects. { $count } is the number, { $shown } the same number as text.
settings-delete-projects-counted =
    { $count ->
        [one] 1 project
       *[other] { $shown } projects
    }, with their instructions and the copies of their files

# Second item of the list, before the number of projects is known.
settings-delete-projects-uncounted = Projects, with their instructions and the copies of their files

# Third item of the list, before the size is known. { $place } is "folder" when the models' folder is known ({ $folder } is the folder) and "none" when it is not. { $tool } is the name of a command-line program, written as it is, which the screen shows in a different type.
settings-delete-models-unknown =
    Downloaded models{ $place ->
        [folder] { " " }in { $folder }
       *[none] { "" }
    }, also the ones the { $tool } command-line tool uses

# Third item of the list, with the size of the models. { $size } is the size with its unit, such as 4.2 GB. The other variables are as in settings-delete-models-unknown.
settings-delete-models-size =
    Downloaded models{ $place ->
        [folder] { " " }in { $folder }
       *[none] { "" }
    } ({ $size }), also the ones the { $tool } command-line tool uses

# Third item of the list, when no model has been downloaded. The variables are as in settings-delete-models-unknown.
settings-delete-models-none =
    Downloaded models{ $place ->
        [folder] { " " }in { $folder }
       *[none] { "" }
    } (none), also the ones the { $tool } command-line tool uses

# Fourth item of the list, before the keys are known.
settings-delete-keys-unknown = Keys in your system keychain

# Fourth item of the list, with the keys that are saved. { $encrypted } is "yes" when the data is encrypted and its key goes too, "no" when not. { $keys } is the names of the keys, separated by commas.
settings-delete-keys-listed =
    Keys in your system keychain{ $encrypted ->
        [yes] , including the key that opens your data
       *[no] { "" }
    }: { $keys }

# Fourth item of the list, when no key is saved. { $encrypted } is "yes" when the data is encrypted and its key goes too, "no" when not.
settings-delete-keys-none =
    Keys in your system keychain{ $encrypted ->
        [yes] , including the key that opens your data
       *[no] { "" }
    }: none saved

# Fourth item of the list, when the keys could not be read (settings-delete-keys-problem says why, below it). { $encrypted } is "yes" when the data is encrypted and its key goes too, "no" when not.
settings-delete-keys-unlisted =
    Keys in your system keychain{ $encrypted ->
        [yes] , including the key that opens your data
       *[no] { "" }
    }

# Warning under the fourth item when the keys could not all be read. { $problem } says why (written by the system).
settings-delete-keys-problem = Couldn't check all of them. { $problem }

# Fifth item of the list: what a web page keeps in the app's window.
settings-delete-app-storage = App storage of this window

# Sixth item of the list: the files the app writes its log to.
settings-delete-logs = The app's log files

# Bold sentence after the list.
settings-delete-cant-undo = This can't be undone.

# Rest of the text after the list.
settings-delete-after = Your accounts with providers are not affected. Skills you wrote yourself stay in your skills folder.

# Rest of the text after the list, when the data is encrypted: the app starts again to finish.
settings-delete-after-restart = Almend restarts to finish deleting. Your accounts with providers are not affected. Skills you wrote yourself stay in your skills folder.

## Tool calls in a chat: the card that shows a tool running, done or failed, the card that asks the person to allow a tool, and the card that asks whether a call that was interrupted went through.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("tools") by ToolCards.tsx (and by AnswerSteps.tsx and RunProgress.tsx for the labels).
## The approval card is a security prompt: what the person reads before allowing a tool. A translation of it must be read and approved by a person who reads that language before it is used, and must not soften, shorten or add to what is said.

### Names of the app's own tools

# Name of the app's tool that makes a new artifact (a document, page or drawing shown beside the chat).
tool-label-artifact-create = Create artifact

# Name of the app's tool that writes an artifact again from the start.
tool-label-artifact-rewrite = Rewrite artifact

# Name of the app's tool that changes a part of an artifact.
tool-label-artifact-update = Edit artifact

# Name of the app's tool that reads the instructions for making artifacts.
tool-label-artifact-guide = Read the artifact guide

# What the status line says while the model writes a call to the app's tool that makes an artifact.
tool-doing-artifact-create = Writing the artifact

# What the status line says while the model writes a call to the app's tool that rewrites an artifact.
tool-doing-artifact-rewrite = Rewriting the artifact

# What the status line says while the model writes a call to the app's tool that edits an artifact.
tool-doing-artifact-update = Editing the artifact

# What the status line says while the model writes a call to the app's tool that reads the artifact guide.
tool-doing-artifact-guide = Reading the artifact guide

# What the status line says while the model writes a call to any other tool. { $tool } is the tool's own name: do not translate it.
tool-doing-other = Writing a call to { $tool }

# A tool's name with the name of the server it belongs to, as one name. { $server } and { $label } are names: do not translate them. The " · " between them is a separator.
tool-name-with-server = { $server } · { $label }

### The card of a tool call

# Shown when a tool gave back no message.
tool-no-message = No message from the tool.

# What a call that the model's output limit cut off says in place of the model's text. "It's continuing" means the app is carrying on the answer by itself.
tool-cut-off-line = Cut off at the model's output limit. It's continuing in smaller steps.

# Read out when a call that was tried more than once has ended well. { $label } is the tool's name, { $count } the number of tries.
tool-said-done = { $label }, done after { $count } tries

# Read out when a call that was tried more than once has failed. { $label } is the tool's name, { $count } the number of tries.
tool-said-failed = { $label }, failed after { $count } tries

# Name of the card's header button (read out) while a call that was tried more than once is running. { $name } is the tool's name, { $count } the number of the try.
tool-head-running = { $name }, running, try { $count }

# Name of the card's header button (read out) after a call that was tried more than once has ended. { $name } is the tool's name, { $count } the number of tries. { $outcome } says how it ended: done, declined (the person did not approve it), refused (it was not allowed to run), cut_off or failed.
tool-head-ended = { $name }, { $outcome ->
    [done] done
    [declined] not approved
    [refused] didn't run
    [cut_off] cut off
   *[failed] failed
  } after { $count } tries

# Shown in the card's header while the call runs. { $secs } is the seconds so far; "s" is the short form of seconds.
tool-running = Running { $secs } s

# The same, for a call that is on its second or later try. { $count } is the number of the try.
tool-running-try = Running { $secs } s · try { $count }

# Shown in the card's header when the call has ended well.
tool-done = Done

# Shown after "Done" or after how a call failed, when it took more than one try. { $count } is the number of tries.
tool-after-tries = after { $count } tries

# Shown in the card's header when a call failed.
tool-failed = Failed

# Shown in the card's header when the person did not approve the call, so it did not run.
tool-not-approved = Not approved

# Shown in the card's header when the call was not allowed to run at all (for example the tool is switched off).
tool-didnt-run = Didn't run

# Shown in the card's header when the model's output limit cut the call off.
tool-cut-off = Cut off

# Note under the card when the call asked first because the chat had read content from outside.
tool-after-read = Asked first because this chat had read content from outside.

# Button that connects a tool server again, when the call failed because the server could not be reached.
tool-reconnect = Reconnect

# Button that answers again, when a call failed and the answer can be tried again.
tool-retry = Retry

# Heading of the list of tries of one call.
tool-attempts = Attempts

# Name of one try in that list. { $n } is its number.
tool-try = Try { $n }

# What a try that is still going on says in place of a message.
tool-try-running = Running

# What a try that has ended well says in place of a message.
tool-try-ran = Ran

# Label at the end of a try's row when it is still going on.
tool-state-running = Running

# Label at the end of a try's row when it ended well.
tool-state-done = Done

# Label at the end of a try's row when it failed.
tool-state-failed = Failed

# Heading above the text of an error.
tool-error = Error

# Heading above the tool's own name, in the open card.
tool-tool = Tool

# Heading above what was sent to the tool, in the open card.
tool-arguments = Arguments

# Heading above what the tool gave back, in the open card.
tool-result = Result

### What a tool is judged by (the risk badge)

# Badge: the tool only reads data.
risk-read = Reads data

# Badge: the tool changes data on this computer.
risk-low-write = Changes local data

# Badge: the tool acts outside the app, for example by sending something or changing something on another service.
risk-external-write = Acts outside the app

# Badge: the tool can delete or overwrite data.
risk-destructive = Can delete or overwrite

# Badge: the tool handles sensitive data.
risk-sensitive = Sensitive

### The approval card

# Label above the exact arguments the tool will be given. { $what } is the tool's name with its server (for example "files · write_file"), or the capability's own name: do not translate it.
approval-receive = { $what } will receive

# Reason line when a tool always asks, whatever the person chose before. "Each use is recorded" means the app keeps a record of every use.
approval-always-asks = This tool always asks, and each use is recorded.

# Added after the line above when the chat has also read content from outside. Starts the second sentence of one line.
approval-also-read = This chat has also read content from outside.

# Reason line when the chat has read content from outside, so the app asks even for a tool the person allowed before.
approval-read-first = This chat has read content from outside, so it asks first.

# Added after the line above when the person's choice "Allow 8 hours" (the name of the button below) is paused for this call. The quotes belong to the name of that button: keep them, and keep the name the same as the button's.
approval-paused-grant = Your “Allow 8 hours” for this tool is paused for this call.

# Added after the line above when the person's choice "Run without asking" (the name of a setting for this tool) is paused for this call. Keep the name the same as the setting's.
approval-paused-run = Your “Run without asking” for this tool is paused for this call.

# Heading of the list of what the chat read from outside.
approval-what-read = What it read

# One item of that list: the chat searched the web.
approval-read-web-search = Web search

# One item of that list: the chat read from an add-on. { $name } is the add-on's name: do not translate it.
approval-read-addon = Add-on · { $name }

# One item of that list: the chat read an attached document. { $name } is the document's name: do not translate it.
approval-read-document = Attached document · { $name }

# One item of that list: the chat read from a tool server. { $name } is the server's name: do not translate it.
approval-read-server = Tool server · { $name }

# Button that lets this one call run. It is followed by the key that does the same.
approval-allow-once = Allow once

# Label above a tool's result that looks like it holds a secret. { $what } is the tool's name with its server (for example "files · read_file"), or the capability's own name: do not translate it.
approval-result-of = Result of { $what }

# Reason line on an approval card whose arguments look like they hold a key, token or password.
approval-secret-arguments = These arguments look like they hold a key, token or password. Check them before they go anywhere.

# Reason line on an approval card for a tool's result that looks like it holds a key, token or password.
approval-secret-result = This result looks like it holds a key, token or password. Let it through only if you expect that.

# Button that lets a tool's result, which looks like it holds a secret, through to the chat. It is followed by the key that does the same.
approval-let-through = Let it through

# Button that lets this tool run for the rest of the chat for the next 8 hours without asking again.
approval-allow-8h = Allow 8 hours

# Button that refuses the call. It is followed by the key that does the same.
approval-deny = Deny

### The card that asks whether a call that was interrupted went through

# Name of the card for screen readers, and the badge in its header.
unknown-outcome = Outcome unknown

# Question in the card's header.
unknown-title = Did this go through?

# First sentence of the card's text. It follows the capability's own name, which is set in code type before it: do not translate it, and begin with this sentence's verb.
unknown-interrupted = was interrupted, so it may or may not have happened.

# Second part of the card's text: what the person should do, and that the app waits.
unknown-check = Check, then tell the app. It won't run this again until you do.

# Button: the call did happen.
unknown-went-through = It went through

# Button: the call did not happen.
unknown-didnt-happen = It didn't happen

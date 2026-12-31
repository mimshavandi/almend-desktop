## Add-ons: the consent dialog, Settings › Add-ons (the list, the daily token budget, one add-on's page with what it may do, its tools and background jobs) and the views an add-on draws.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("addons") by Addons.tsx, AddonConsent.tsx, AddonTools.tsx, AddonView.tsx and addonText.ts.
## An add-on is a small program built into this copy of Almend. It asks for each thing it may do, and the person answers one at a time.
## Add-on names, versions, tool names, job names, hosts and the sentences an add-on writes itself are shown as they are and are not in this file.

### What an add-on may do: the names and help of each permission

# Name of the permission to read the person's chats. Label of a checkbox in the consent dialog and of a switch on the add-on's page.
addons-perm-chats-read = Read your chats

# Name of the permission to remember things between chats.
addons-perm-memory = Remember things between chats

# Name of the permission to search the files of the person's projects.
addons-perm-knowledge = Search your project files

# Name of the permission to call other tools (the tools of connected services).
addons-perm-tools = Use other tools

# Name of the permission to show system notifications.
addons-perm-notify = Show notifications

# Name of the permission to send data to the internet.
addons-perm-network = Send data to the internet

# Name of the permission to run background jobs on a schedule.
addons-perm-jobs = Run background jobs

# Name of the permission to use the person's chat and background models. The consent text for it must match the Rust text word for word.
addons-perm-models = Use your models

# Help under "Read your chats" while nothing is chosen yet.
addons-help-chats-read = Its messages and titles, in the chats you choose.

# Help under "Remember things between chats". "Settings › Add-ons" is the name of the screen this text is on: write it as that screen's title is written.
addons-help-memory = You can see and delete everything it remembers in Settings › Add-ons.

# Help under "Search your project files".
addons-help-knowledge = Only in the projects you choose.

# Help under "Use other tools". { $tools } is the list of tool names the add-on asked for, written by the add-on (for example mcp.calendar.create_event, mcp.mail.send): keep it after the colon and do not translate it.
addons-help-tools = These tools, which still ask you before they change anything: { $tools }

# Help under "Show notifications".
addons-help-notify = Through your system's notifications.

# Help under "Send data to the internet". { $hosts } is the list of web addresses it may send to, written by the add-on. "Delete all local data" is the name of a button in Settings.
addons-help-network = Only to { $hosts }. What it sends there leaves this computer, and Delete all local data can't remove it.

# Help under "Run background jobs".
addons-help-jobs = Each job stays off until you turn it on. Jobs never approve anything on their own.

# Help under "Use your models". Approved wording: it must say the same as the same text in the app's Rust code. "Local models only" is the name of a switch on the add-on's page.
addons-help-models = Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on this computer.

# The same help when the choice is made for a paired computer that runs the add-on. { $node } is that computer's name.
addons-help-models-node = Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on { $node }.

### "Local models only" and the question about cloud models

# Label of the switch under "Use your models" that keeps the add-on to models on this computer.
addons-local-only-label = Local models only

# Name of that switch for a screen reader. { $name } is the add-on's name.
addons-local-only-aria = Local models only for { $name }

# Help under that switch while "Use your models" is not allowed yet. “Use your models” is the permission's name: write it as that name is written.
addons-local-only-need = Allow “Use your models” first.

# Help under that switch while it is on. { $name } is the add-on's name.
addons-local-only-on = { $name } uses your Chat model only when it runs on this computer.

# Help under that switch while it is off and only the Chat model's provider was asked about.
addons-local-only-chat = Uses your Chat model wherever it runs. Background jobs use only models on this computer until you allow more.

# Help under that switch while it is off and both the Chat and the Background model's providers were asked about.
addons-local-only-both = Uses your Chat and Background models wherever they run.

# Read out after the switch is turned on. { $name } is the add-on's name.
addons-local-only-now-on = Local models only is on for { $name }

# Title of the question when no cloud Background model is chosen. { $name } is the add-on's name.
addons-cloud-title-one = Let { $name } use a cloud model?

# Title of the question when the Background model is in the cloud too. { $name } is the add-on's name.
addons-cloud-title-many = Let { $name } use cloud models?

# Button that says yes to the question above (one cloud model).
addons-cloud-allow-one = Allow cloud

# Button that says yes to the question about cloud models (more than one).
addons-cloud-allow-many = Allow cloud models

# Button that says no to either question. It is the answer already chosen.
addons-cloud-keep = Keep local only

# The question's text when only the Chat model is in the cloud. { $name } is the add-on's name. Approved wording.
addons-cloud-body-chat = What { $name } reads (your chats, files or tool results) may then be sent to your Chat model’s provider.

# The question's text when the Chat and the Background models are in the cloud. { $name } is the add-on's name, { $chat } and { $background } are the providers' names. Approved wording.
addons-cloud-body-both = { $name } reads your mail and other content. If you allow this, what it reads may be sent to your Chat model’s provider ({ $chat }) and your Background model’s provider ({ $background }). Each provider’s terms apply.

# The question's text when only the Background model is in the cloud. { $name } is the add-on's name, { $background } the provider's name. Approved wording.
addons-cloud-body-background = { $name } reads your mail and other content. If you allow this, what it reads may be sent to your Background model’s provider ({ $background }). Each provider’s terms apply.

# Read out after the person allows cloud models. { $name } is the add-on's name.
addons-cloud-allowed = { $name } may use cloud models

### Schedules, runs and token use

# A job that runs once a day. { $time } is the time of day, such as 07:00.
addons-schedule-daily = Every day at { $time }

# A job that runs every few hours. { $count } is the number, { $shown } the same as text.
addons-schedule-hours = { $count ->
    [one] Every hour
   *[other] Every { $shown } hours
  }

# A job that runs every few minutes. { $count } is the number, { $shown } the same as text.
addons-schedule-minutes = { $count ->
    [one] Every minute
   *[other] Every { $shown } minutes
  }

# What a job used in tokens. { $today } and { $week } are numbers as text. A token is a small piece of text a model reads or writes.
addons-tokens-today = Tokens: { $today } today · { $week } in the last 7 days

# What a job used when it used nothing in the last 7 days.
addons-tokens-none = No tokens used in the last 7 days

# Row of the table of token use by day: today.
addons-day-today = Today

# Row of the table of token use by day: the day before today.
addons-day-yesterday = Yesterday

# How long a missed run stays useful, in hours. { $count } is the number, { $shown } the same as text. Part of a choice in a list, after "Run once, if still useful".
addons-within-hours = { $count ->
    [one] within { $shown } hour
   *[other] within { $shown } hours
  }

# How long a missed run stays useful, in minutes. { $count } is the number, { $shown } the same as text. English says "1 minutes" for one minute today; the wording is kept as it was.
addons-within-minutes = { $count ->
    [one] within { $shown } minutes
   *[other] within { $shown } minutes
  }

# A choice in the "If missed" list: run a missed job once if it still helps. { $within } is the time it stays useful, such as "within 6 hours".
addons-rule-catch-up = Run once, if still useful ({ $within })

# A choice in the "If missed" list: ask the person when a job was missed.
addons-rule-ask = Ask me

# A choice in the "If missed" list: do not run a missed job.
addons-rule-skip = Skip

# What the "If missed" list shows when the person has not chosen. { $rule } is one of the choices, such as "Ask me".
addons-rule-choice = The add-on's choice: { $rule }

# Label of the "If missed" list, and its heading when the list is open.
addons-rule-label = If missed

# A job's latest run, still running, which started after it was due. { $missed } is the time it was due, such as 07:00.
addons-run-late-running = Missed at { $missed } · Running late now

# A job's latest run, running now.
addons-run-running = Running now

# A run that finished after it was due. { $missed } is the time it was due, { $ran } the time it started, such as 07:00.
addons-run-late-ran = Missed at { $missed } · Ran late at { $ran }

# A run that finished on time. { $ran } is the time it started, such as 07:00 or a date and time.
addons-run-ran = Last ran { $ran }

# A run that was skipped for a reason written by the system. { $when } is the time it was due, { $reason } the reason.
addons-run-skipped-reason = Skipped { $when }: { $reason }

# A run that was skipped because it was no longer useful when Almend opened. { $when } is the time it was due.
addons-run-skipped-stale = Skipped { $when }: it was no longer useful by the time Almend was open

# A run that was skipped. { $when } is the time it was due.
addons-run-skipped = Skipped { $when }

# A run that failed. { $when } is the time it started.
addons-run-failed = Last run failed at { $when }

# A run that failed, with the reason written by the system. { $when } is the time it started, { $reason } the reason.
addons-run-failed-reason = Last run failed at { $when }: { $reason }

# A run that took too long and was stopped. { $when } is the time it started.
addons-run-timed-out = Last run at { $when } took too long and was stopped

# A run the person or the app stopped. { $when } is the time it started.
addons-run-cancelled = Last run at { $when } was stopped

# A run that was cut off when Almend closed. { $when } is the time it started.
addons-run-interrupted = Last run at { $when } was interrupted when Almend closed

# Small mark next to a run that was skipped because it did not fit the daily token budget.
addons-over-budget = Over budget

### Reading what a connected service returns

# Label of a switch or checkbox: the add-on may read what a connected service's tools return. { $service } is the service's name, such as Gmail.
addons-origin-label = Read what { $service } returns

# The same, for a paired computer. { $service } is the service's name, { $node } the computer's name.
addons-origin-label-node = Read what { $service } returns on { $node }

# Help under that choice when it is made for a paired computer. { $addon } is the add-on's name, { $service } the service's name, { $node } the computer's name. Approved wording.
addons-origin-help-node = { $addon } can read what { $service }'s tools return when its jobs on { $node } use them. Each call still asks you first. What it keeps from it is removed when you take this away or disconnect { $service } from { $node }.

# Help under that choice. { $addon } is the add-on's name, { $service } the service's name. Approved wording.
addons-origin-help = { $addon } can read what { $service }'s tools return and what came from { $service } in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect { $service } or take this away. It goes to a cloud model only if you've allowed that for { $service }.

# The same help while the choice is on. It adds that turning it off removes what the add-on kept.
addons-origin-help-granted = { $addon } can read what { $service }'s tools return and what came from { $service } in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect { $service } or take this away. It goes to a cloud model only if you've allowed that for { $service }. Turning this off removes what it kept from { $service }.

# Read out after the person allows reading a service. { $addon } is the add-on's name, { $service } the service's name.
addons-origin-on = { $addon } can read what { $service } returns

# Read out and shown briefly after the person takes this away. { $addon } is the add-on's name, { $service } the service's name.
addons-origin-off = { $addon } no longer reads { $service }. What it kept from { $service } was removed.

### Settings › Add-ons: the list

# Name of the list of add-ons for a screen reader.
addons-list-label = Add-ons in this copy of Almend

# Text above the list of add-ons. "Delete all local data" is the name of a button in Settings.
addons-list-intro = Built into this copy of Almend. They follow the same rules as everything else: tools ask before they change things, and Delete all local data removes their data too.

# Label of the switch that pauses every add-on's background jobs.
addons-pause-label = Pause all background jobs

# Help under that switch. “Run now?” is a question a job asks; Run now is the name of its button.
addons-pause-help = Stops every job, catch-up run and pending “Run now?” question until you turn it back on.

# Shown when a change could not be saved. { $reason } is the cause, written by the system; it follows after a space.
addons-change-error = Couldn't change that. { $reason }

# Shown when the list of add-ons could not be read. { $reason } is the cause, written by the system; it follows after a space.
addons-load-error = Couldn't load your add-ons. { $reason }

# Button next to an error that tries again.
addons-retry = Retry

# An add-on's version, under its name in the list and on its page. { $version } is the version, such as 1.2.0.
addons-version = Version { $version }

# Button on a row that opens the add-on's page.
addons-open = Open

# Name of that button for a screen reader. { $name } is the add-on's name.
addons-open-aria = Open { $name }

# Mark on a row: the add-on could not start.
addons-status-not-running = Not running

# Mark on a row: the person turned the add-on off.
addons-status-off = Off

# Mark on a row: calls or questions are waiting for the person. { $count } is how many.
addons-status-waiting = Waiting for you · { $count }

# Mark on a row: the add-on has not been allowed what it asks for.
addons-status-needs-ok = Needs your OK

# Mark on a row: today's token budget is used up. { $time } is the time it was reached, such as 09:00.
addons-status-budget = Budget reached · { $time }

# Mark on a row: background jobs are paused.
addons-status-paused = Paused

### Settings › Add-ons: the daily token budget

# Heading of the card for the daily token budget.
addons-budget-title = Daily token budget

# Text under that heading. A token is a small piece of text a model reads or writes.
addons-budget-intro = Counts the tokens background jobs send to your models and get back, all add-ons together. A run that wouldn't fit doesn't start. A run that has started always finishes.

# Warning when the budget is used up. { $time } is the time it was reached, such as 09:00.
addons-budget-reached = Daily budget reached at { $time }. Background jobs run again tomorrow, or raise the budget.

# Shown when today's use could not be read. { $reason } is the cause, written by the system; it follows after a space.
addons-budget-read-error = Couldn't read today's token use. { $reason }

# Label of the switch that turns the limit on.
addons-budget-switch = Limit tokens a day

# Label of the field for the number of tokens.
addons-budget-field = Tokens a day

# Help under the field when the jobs used nothing in the last 7 days.
addons-budget-help-none = Your jobs haven't used any tokens in the last 7 days.

# Help under the field. { $tokens } is a number as text.
addons-budget-help-max = Your jobs used at most { $tokens } tokens on one day in the last 7 days.

# Shown under the field when the number is not valid. { $min } is the smallest number, as text.
addons-budget-invalid = Enter a whole number of { $min } or more.

# Read out after the budget is saved.
addons-budget-saved = Budget saved

# Read out after the limit is removed.
addons-budget-removed = Limit removed

# Shown when the budget could not be saved. { $reason } is the cause, written by the system; it follows after a space.
addons-budget-save-error = Couldn't save the budget. { $reason }

# Name of the bar that shows today's use, for a screen reader.
addons-budget-meter = Tokens used today

# Today's use against the limit, shown and read out. { $used } and { $limit } are numbers as text.
addons-budget-used-of = { $used } of { $limit } tokens used today

# Today's use when there is no limit. { $used } is a number as text.
addons-budget-used = { $used } tokens used today

### An add-on's page

# Button that goes back to the list of add-ons.
addons-back = Add-ons

# Shown when an add-on's page could not be read. { $reason } is the cause, written by the system; it follows after a space.
addons-page-load-error = Couldn't load this add-on. { $reason }

# Label of the switch that turns the add-on on or off. { $name } is the add-on's name.
addons-use = Use { $name }

# Read out after the add-on is turned on. { $name } is the add-on's name.
addons-is-on = { $name } is on

# Read out after the add-on is turned off. { $name } is the add-on's name.
addons-is-off = { $name } is off

# Button next to a warning that opens the question about cloud models.
addons-review-ellipsis = Review…

# Button next to a warning that goes to the daily token budget.
addons-budget-change = Change budget

# Warning on the add-on's page when the budget is used up. { $time } is the time it was reached, such as 09:00.
addons-budget-reached-page = Daily budget reached at { $time }. Its jobs run again tomorrow, or raise the budget.

# Heading of the card that lists what the add-on may do.
addons-perms-title = What it may do

# Button next to a warning that opens the consent dialog.
addons-perms-review = Review

# Warning when nothing was allowed yet. { $name } is the add-on's name.
addons-perms-none = { $name } hasn't been allowed anything yet.

# Warning when a new version asks for more. { $version } is the version, { $count } the number of new permissions, { $shown } the same as text.
addons-perms-more = { $count ->
    [one] Version { $version } asks for { $shown } more permission.
   *[other] Version { $version } asks for { $shown } more permissions.
  }

# Read out after a permission is turned on. { $label } is the permission's name, such as "Read your chats".
addons-perm-on = { $label } turned on

# Read out after a permission is turned off. { $label } is the permission's name.
addons-perm-off = { $label } turned off

# Help under "Read your chats" once allowed for every chat.
addons-chats-all = Its messages and titles, in all chats.

# Help under "Read your chats" once allowed for the chats of some projects. { $count } is the number of projects, { $shown } the same as text.
addons-chats-projects = { $count ->
    [one] Its messages and titles, in the chats of { $shown } chosen project.
   *[other] Its messages and titles, in the chats of { $shown } chosen projects.
  }

# Help under "Search your project files" once allowed for some projects. { $count } is the number of projects, { $shown } the same as text.
addons-knowledge-projects = { $count ->
    [one] In { $shown } chosen project.
   *[other] In { $shown } chosen projects.
  }

# Heading of the card that lists the add-on's background jobs.
addons-jobs-title = Background jobs

# Text under that heading.
addons-jobs-intro = Jobs run while Almend is open. They never approve anything on their own.

# Read out after a job is turned on. { $job } is the job's name.
addons-job-on = { $job } on

# Read out after a job is turned off. { $job } is the job's name.
addons-job-off = { $job } off

# Read out after the person answers "Run it now?" with Run now. { $job } is the job's name.
addons-job-runs-now = { $job } runs now

# Read out after the person answers "Run it now?" with Skip. { $job } is the job's name.
addons-job-skipped = { $job } skipped

# Read out after the person allows one held call.
addons-held-allowed = Allowed once

# Read out after the person dismisses one held call.
addons-held-dismissed = Dismissed

# Label of the switch that turns a job on. { $job } is the job's name.
addons-job-run-switch = Run { $job }

# Mark next to a job: something waits for the person.
addons-job-waiting = Waiting for you

# Mark next to a job: its latest run failed.
addons-job-failed = Failed

# A job that is on and has not run yet.
addons-job-never-ran = Hasn't run yet

# A job that is off and has not run.
addons-job-status-off = Off

# Button that shows or hides a job's history.
addons-history = History

# Name of that button for a screen reader. { $job } is the job's name.
addons-history-aria = History of { $job }

# Name of the table of token use by day for a screen reader. { $job } is the job's name.
addons-usage-aria = Token use by day for { $job }

# Caption of the table of token use by day.
addons-usage-caption = Token use by day

# Heading of the column of days.
addons-usage-day = Day

# Heading of the column of the number of runs.
addons-usage-runs = Runs

# Heading of the column of tokens.
addons-usage-tokens = Tokens

# Shown in the table on a day the job did not run.
addons-usage-no-runs = No runs

# A job was missed while Almend was closed. { $job } is the job's name, { $count } how many runs, { $shown } the same as text. The buttons Run now and Skip follow.
addons-question = { $count ->
    [one] { $job } missed { $shown } run while Almend was closed. Run it now?
   *[other] { $job } missed { $shown } runs while Almend was closed. Run it now?
  }

# Button that runs a missed job now.
addons-run-now = Run now

# Button that skips a missed job.
addons-skip = Skip

# Line above a call that waits for the person. { $addon } is the add-on's name, { $job } the job's name. The call's own summary follows as a heading.
addons-held-who = { $addon } · { $job } wants to

# Mark on a call that waits. { $time } is when it was held, such as 09:00.
addons-held-since = Held since { $time }

# Label above the exact arguments a held call would send. { $tool } is the tool's name.
addons-held-receive = { $tool } will receive

# Button that allows one held call, once.
addons-held-allow = Allow once

# Button that drops one held call.
addons-held-dismiss = Dismiss

# Button next to the message that a budget is needed first.
addons-job-set-budget = Set budget

# Shown when a job's switch stayed off because there is no daily token budget.
addons-job-needs-budget = Set a daily token budget before turning on a job, so background jobs can't use more than you planned.

### The tools an add-on adds

# Heading of the card that lists the tools an add-on gives to models.
addons-tools-title = Tools it adds

# Text under that heading. { $name } is the add-on's name. "Settings › Tools" is the name of a screen: write it as that screen's title is written.
addons-tools-help = What { $name } gives your models to call. Each use follows the rules in Settings › Tools.

# Shown when the add-on is off. { $name } is the add-on's name.
addons-tools-off = { $name } is off, so its tools aren't offered to models. Your marks stay.

# Shown when a mark could not be saved. { $reason } is the cause, written by the system; it follows after a space.
addons-tools-save-error = Couldn't save. Try again. { $reason }

# Label of the switch that makes a tool always ask first.
addons-tools-ask-first = Always ask first

# Name of that switch for a screen reader. { $tool } is the tool's name.
addons-tools-ask-first-aria = Always ask first for { $tool }

# Help under the switch when the add-on set the mark itself. { $name } is the add-on's name.
addons-tools-locked = Set by { $name }. It can't be turned off here.

# Help under the switch.
addons-tools-ask-help = For tools that send, answer or pay. Every use asks you and is recorded.

# Shown next to a switch while the change is being saved. Ends with an ellipsis.
addons-tools-saving = Saving…

# Title of the question before turning the mark off. { $tool } is the tool's name.
addons-tools-stop-title = Stop always asking for { $tool }?

# Button that turns the mark off.
addons-tools-stop = Stop always asking

# Button that keeps the mark.
addons-tools-keep = Keep asking

# Text of that question.
addons-tools-stop-body = After this it can ask once per chat or run without asking, and a job can use it without you. Each use is still recorded.

### The consent dialog

# Title of the dialog the first time an add-on asks. { $name } is the add-on's name.
addons-consent-title-first = What may { $name } do?

# Title of the dialog when a new version asks for more. { $name } is the add-on's name, { $version } the version.
addons-consent-title-more = { $name } { $version } asks for more

# Title of the dialog the first time, when the add-on runs on a paired computer. { $name } is the add-on's name, { $node } the computer's name.
addons-consent-title-first-node = What may { $name } do on { $node }?

# Title of the dialog for a new version, on a paired computer. { $name } is the add-on's name, { $version } the version, { $node } the computer's name.
addons-consent-title-more-node = { $name } { $version } on { $node } asks for more

# Text under the title when the choice is for a paired computer. { $name } is the add-on's name, { $node } the computer's name.
addons-consent-desc-node = { $name } runs on { $node }, also while this computer is off. Choose what it may use there. This computer signs your choice, and { $node } checks it.

# Text under the title the first time. { $name } is the add-on's name. "Settings › Add-ons" is the name of a screen: write it as that screen's title is written.
addons-consent-desc-first = { $name } is built into this copy of Almend. Choose what it may use. You can change this later in Settings › Add-ons.

# Text under the title when a new version asks for more.
addons-consent-desc-more = What you allowed before stays as it is. Choose whether it may also use this.

# Shown when the projects could not be listed. { $reason } is the cause, written by the system; it follows after a space.
addons-consent-projects-error = Couldn't load your projects. { $reason }

# Shown briefly when nothing was allowed. { $name } is the add-on's name.
addons-consent-none = { $name } runs without extra permissions.

# The same for a paired computer. { $name } is the add-on's name, { $node } the computer's name.
addons-consent-none-node = { $name } runs on { $node } without extra permissions.

# Shown when the choices could not be saved. { $reason } is the cause, written by the system; it follows after a space.
addons-consent-save-error = Couldn't save your choices. Try again. { $reason }

# Shown when a paired computer could not be reached. { $node } is its name.
addons-consent-unreachable = Couldn't reach { $node }. Nothing was allowed. Your choices are still here.

# Shown when a paired computer refused the choice. { $node } is its name, { $reason } the cause it gave.
addons-consent-refused = { $node } refused it: { $reason }

# Shown when the choices could not be sent to a paired computer. { $node } is its name, { $reason } the cause, written by the system.
addons-consent-send-error = Couldn't send your choices to { $node }. Nothing was allowed. { $reason }

# Shown instead of a list of projects when there are none.
addons-consent-no-projects = You have no projects yet.

# Label and heading of the list that chooses which chats an add-on may read.
addons-consent-which = Which chats

# A choice in that list.
addons-consent-all-chats = All chats

# A choice in that list.
addons-consent-chosen-chats = Chats in chosen projects

# Name of the list of projects whose chats the add-on may read, for a screen reader.
addons-consent-chats-legend = Projects whose chats it may read

# Name of the list of projects the add-on may search, for a screen reader.
addons-consent-knowledge-legend = Projects it may search

# Help under a permission already allowed from another computer. { $from } is that computer's name. What follows (a scope, hosts, tools) is added after a full stop and a space.
addons-consent-kept = Allowed from { $from }

# Button that leaves the dialog and allows nothing.
addons-consent-not-now = Not now

# Button that saves the ticked permissions.
addons-consent-allow = Allow selected

# The same for a paired computer. { $node } is its name.
addons-consent-allow-node = Allow on { $node }

### What an add-on draws

# Name of the region an add-on draws in, for a screen reader. { $title } is the view's title, { $addon } the add-on's name.
addons-view-region = { $title }, from { $addon }

# Line above the title of a view. { $addon } is the add-on's name.
addons-view-from = From { $addon }

# Read out while a view loads. { $title } is the view's title. Not shown.
addons-view-loading = Loading { $title }

# Button next to an error that draws the view again.
addons-view-retry = Try again

# Shown when a part has been loading for a long time.
addons-view-slow = This is taking longer than usual.

# Shown instead of text written by a model that is not known.
addons-view-unknown-model = Couldn't show this part: the model that wrote it isn't known.

# Shown instead of a part this version cannot draw.
addons-view-unsupported-part = Update Almend to see this part.

# Shown instead of a button this version cannot draw.
addons-view-unsupported-action = Update Almend to use this

# Shown instead of a button that cannot be used in this place.
addons-view-cant-open = Can't open this here

# Shown instead of a button that runs a tool, which cannot be run from here yet.
addons-view-cant-run = Can't run this here yet

# Name of a button that opens the last mail with a person, for a screen reader. { $name } is the item's title.
addons-view-open-mail = Open last mail with { $name }

# Name of a button that opens one of the add-on's settings, for a screen reader. { $label } is the button's text, { $addon } the add-on's name.
addons-view-setting-for = { $label } for { $addon }

# Name of an item with a mark, for a screen reader. { $title } is the item's title, { $badge } its first mark.
addons-view-item-aria = { $title }, { $badge }

# Note under text a model wrote, when it is complete. { $source } is where the model read it, such as "your mail".
addons-view-model-complete = Written by the model from { $source }. Check { $source } for anything important.

# Note under text a model wrote, when it may be incomplete. { $source } is where the model read it, such as "your mail".
addons-view-model-partial = Written by the model from { $source } and may be incomplete. Check { $source } for anything important.

# Shown when two versions of a draft are too long to compare.
addons-view-diff-too-long = Too long to show what changed.

# Heading above the lines that changed between two versions of a draft.
addons-view-diff-title = Changes since the earlier version

# Read out before a line that was added. A space follows it.
addons-view-added = Added:

# Read out before a line that was removed. A space follows it.
addons-view-removed = Removed:

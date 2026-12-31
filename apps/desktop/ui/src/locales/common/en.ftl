## Words and sentences that belong to the whole app, not to one screen: the close and cancel buttons of dialogs, the dismiss button of a toast, and the Stop everything button with its notices.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("common") by Dialog.tsx, ConfirmDialog.tsx, toast.tsx and StopEverything.tsx.

### Dialogs and toasts

# Name of the X button that closes a dialog, read out by screen readers.
dialog-close = Close

# Button of a confirmation dialog that backs out without doing anything. It is the safe choice and has the focus when the dialog opens.
dialog-cancel = Cancel

# Name of the X button on a toast (a short notice that appears at the corner of the window) that closes it.
toast-dismiss = Dismiss

### Stop everything (the button in the toolbar, the menu entry and the keyboard shortcut)

# Label of the button that ends every answer and background job at once. Shown only while something is running.
stop-everything = Stop everything

# Label of that button while it is working, also its screen-reader name and its tooltip. It is switched off then.
stop-stopping = Stopping…

# A number of answers, as part of a list of what is running or was stopped. { $count } is the number, { $shown } the same as text.
stop-count-answers = { $count ->
    [one] { $shown } answer
   *[other] { $shown } answers
  }

# A number of background jobs, as part of a list of what is running or was stopped. { $count } is the number, { $shown } the same as text.
stop-count-jobs = { $count ->
    [one] { $shown } background job
   *[other] { $shown } background jobs
  }

# A number of requests that were sent to AI models, as part of a list of what is running or was stopped. { $count } is the number, { $shown } the same as text.
stop-count-requests = { $count ->
    [one] { $shown } model request
   *[other] { $shown } model requests
  }

# One background job that was stopped, as part of a list of what was stopped. Never a number.
stop-one-job = a background job

# Tooltip of the Stop everything button. { $what } is a list of what is running, such as "1 answer and 2 background jobs".
stop-tooltip = Stops { $what }

# Notice when Stop everything was used and nothing was running.
stop-nothing = Nothing was running.

# First sentence of the notice after Stop everything. { $kind } says what happened: "stopped" (only things were stopped), "paused" (only background jobs were paused), "already" (background jobs had been paused before), and the combinations "stopped-paused", "stopped-already", and the same with "-list" when more than one thing was stopped. { $stopped } is the list of what was stopped, such as "1 answer and a background job".
stop-done = { $kind ->
   *[stopped] Stopped { $stopped }.
    [paused] Paused background jobs.
    [already] Background jobs were already paused.
    [stopped-paused] Stopped { $stopped } and paused background jobs.
    [stopped-paused-list] Stopped { $stopped }, and paused background jobs.
    [stopped-already] Stopped { $stopped } and background jobs were already paused.
    [stopped-already-list] Stopped { $stopped }, and background jobs were already paused.
  }

# Sentence in that notice: answers that did not stop in time. { $count } is the number, { $shown } the same as text.
stop-left-answers = { $count ->
    [one] One answer didn't stop in time and may still be saved.
   *[other] { $shown } answers didn't stop in time and may still be saved.
  }

# Sentence in that notice: a background job that did not end in time.
stop-left-job = A background job didn't end in time and may still finish.

# Sentence in that notice: the background jobs could not be paused. { $hasReason } is "yes" when the app has a reason to show; { $reason } is that reason, in English for now.
stop-not-paused = { $hasReason ->
    [yes] Background jobs weren't paused. { $reason }
   *[no] Background jobs weren't paused.
  }

# Sentence in that notice: the person's other device (their Node) did not answer when asked to stop, so its jobs still run. "Node" is the product's name for that device and stays.
stop-node-silent = Your Node didn't answer, so its jobs are still running.

# Button in that notice: starts the background jobs again that Stop everything paused.
stop-resume = Resume jobs

# Notice after the person pressed Resume jobs and it worked.
stop-resumed = Background jobs resumed.

# Error notice when Resume jobs failed. { $reason } is the error, in English for now.
stop-resume-failed = Couldn't resume background jobs. { $reason }

# Error notice when Stop everything itself failed. { $reason } is the error, in English for now.
stop-failed = Couldn't stop everything. { $reason }

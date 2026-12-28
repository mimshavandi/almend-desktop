# Automations

**Not in the app yet.** You can't make an automation today. This page describes how they are designed to work, so you know what to expect. The code that checks and stores an automation exists; the part that runs one, and the screens, don't. The design is in [ADR-0043](../adr/0043-automations.md) and may change before it ships.

An automation (the design calls it a *flow*) is a task that starts on its own, for example every weekday at 8, and then does a few steps, like reading new mail, summarising it with a model and telling you.

## How you make one

You describe it in your own words, and a model proposes the steps. You review them as a diagram and as a plain list with one sentence per step. A new automation is **off** until you turn it on, and turning it on is a separate step where you choose what may run without asking. Changing it later asks you to review again if the change adds a step that does more than read, adds a destination, or changes what feeds a step that runs without asking.

The model that proposes the steps never sees your mail or files while it does this. A description is only ever text you typed, never text from a mail, a page or a tool result.

## What runs without asking

- Steps that only read.
- A step you marked **Run without asking** when you turned the automation on.

## What always asks

An automation's step waits in a queue of held approvals, on this computer and on a paired phone, until you answer. The question shows the automation, the step and the exact details. It never turns into a yes after a delay. The answer covers exactly what was shown; if the automation is edited, turned off or deleted, the answer no longer counts.

**Run without asking** can never be chosen for:

- steps that delete or overwrite things, or touch sensitive data;
- payments and purchases;
- clicking and typing in a web page;
- a recipient or address you haven't named.

## The fixed-destination rule

If an automation reads something written by someone else, such as an incoming mail, its run is treated as untrusted. In such a run, a step marked **Run without asking** still runs only if you fixed where it goes when you set the automation up: the recipient, the address, the folder, the account. The content, such as a summary's text, can come from the mail. Where it goes can't.

A step that would send something to an address found in the mail, such as "reply to the sender", asks every time and shows that address. A search or fetch whose address or query comes from the mail asks too. This stops a stranger's mail from making an automation send your data somewhere else.

## Where they run

On this computer while the app is open. If you have paired an Almend Node, the Node runs them instead, and this computer doesn't. Only one of them runs your automations at a time.

## Missed runs

If the computer (or the Node) was off when a timed run was due, a rule for that automation decides what happens when Almend starts again. The default runs it **once**, marked late, if the missed time is recent enough, and skips it if not. The other two rules ask you ("Run now" or "Skip") or drop the missed run. However many runs were missed, there is at most one catch-up, never a burst. The status says what happened, such as "missed at 07:00, ran late at 10:02" or "skipped". Quiet hours hold a timed run until they end.

## Limits and failing safely

- A run has at most 50 steps and 10 minutes.
- You set a spending cap for paid models. A step that would pass it doesn't start.
- If something is missing (a connection, a permission, a model), the run stops at that step, records why and tells you. It doesn't use another account or model instead.
- **Pause all** stops every automation.

See [Tools and approvals](tools-and-approvals.md) for how tool calls ask for your OK in a chat.

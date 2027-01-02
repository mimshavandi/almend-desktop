# Reporting a problem

Both kinds of report open a form on GitHub in your browser. You need a GitHub account to send it. Nothing from your chats is sent: you decide what to write in the form.

## Something in the app went wrong

Go to **Settings → About → Help and legal** and select **Report a problem**. The form opens with the app version and your operating system filled in.

### The log

Almend keeps a log on this computer, in the `logs` folder of its data folder. **Settings → About → Help and legal → Open log folder** opens it. For a failed answer it records the provider, the model, the HTTP status, the provider's error type and code and its request id: never your chats, files, a provider's error text or keys. It keeps `almend.log` and the three files before it, at most 2 MB each, and deletes the oldest. Nothing is sent: attach the newest file to a report only if you want to. **Delete all local data** deletes the log files too.

## An answer was wrong, harmful or offensive

Select the flag button (**Report this answer**) under the answer. The form opens with the app version, your operating system and the identifier of the model that wrote the answer (for example `local:qwen3-4b-q4_k_m`) filled in. Paste the parts of the chat you want to share yourself.

Answers come from the model you chose, not from Almend. For problems with a provider's model, you can also report to that provider.

## Security problems

Don't report security problems in a public form. Follow [SECURITY.md](../../SECURITY.md) instead.

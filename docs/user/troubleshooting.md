# Troubleshooting

## "Connect a model to start chatting"

No model is ready yet. Select **Connect a model** and add one: download a model on this device, or save a provider key. See [Adding a model](models.md).

## A model shows "Won't fit" or "Memory pressure"

Your computer probably doesn't have enough memory for that model. Choose one marked **Ready** instead, or a smaller version of the same model from Hugging Face (see [Adding a model](models.md#add-a-model-from-hugging-face)). Closing other apps can help a model marked **Caution** or **Memory pressure**.

## A download failed or stopped

Select **Retry** (or **Resume** if you paused it). The download continues from where it stopped. If it keeps failing, check your connection and that there's enough free disk space for the size shown on the row.

## An answer failed

The error under the answer says what happened. Select **Retry** to try again.

- **The provider stopped responding.** If a provider sends nothing for 5 minutes, or goes silent for 60 seconds in the middle of an answer, the answer stops with an error. Retry, or check the provider's status page.
- **A key problem.** Check that the key is still valid in your account with the provider, then paste it again in **Settings → Models → Providers**.

## "This model has no chat template"

The model file doesn't say how to write a chat prompt for it, so Almend can't use it for chat. Choose another model, or another version of the same model from Hugging Face. See [Chat templates](models.md#chat-templates).

## macOS asks for keychain access

Provider keys are stored in your system keychain. macOS may ask whether Almend can use it. Allow it, or the app can't read your saved keys.

## "Almend can't open your data"

Almend's key for your encrypted data isn't in your keychain, or doesn't open it. This happens after a reinstall, a new user account or a restored backup. Nothing was changed. If the window has a **Recovery key** box, type your recovery key there and choose **Open my data**. See [Encrypted data](encrypted-data.md#when-almend-cant-open-your-data).

## A tool call is stuck on "Did this go through?"

See ["Did this go through?"](tools-and-approvals.md#did-this-go-through).

## Remove one downloaded model

There's no button for this in the app yet. Downloaded models are in the folder shown in **Settings → Models**; you can delete a model's files there with the app closed. To remove all of them along with everything else, use **Delete all local data** (see [Privacy and your data](privacy.md)).

## Still stuck

[Report a problem](reporting-a-problem.md).

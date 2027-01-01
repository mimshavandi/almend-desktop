# Adding a model

Almend Desktop doesn't come with a model. Add one in **Settings → Models**, in either of two ways:

- **On this device:** download an open model and run it on your computer. Nothing you type leaves your computer.
- **Your own key:** add an API key for Anthropic, OpenAI, Google Gemini or Moonshot (Kimi). Your messages go to that provider under your account with them.

You can do both and switch between them.

## On this device

The **On this device** card lists 14 open models in a built-in catalogue, from small ones to large ones: 11 for chat and 3 embedding models.

Under its title, a line says where local models run on this computer:

- **On the graphics card**, with its name and memory. On Windows and Linux this works with NVIDIA, AMD and Intel graphics that have a current driver.
- **On the built-in graphics**, which share the computer's memory (Apple Silicon Macs, laptops with integrated graphics).
- **On the processor**, when there is no graphics chip Almend can use (for example in a virtual machine, or without a graphics driver). Models still work, but replies are slower; smaller models are a good fit.

Whether a model fits (below) is worked out for that graphics card or memory.

Each row shows:

- The model's name and its size. When you have more than one copy of a model, each says how it differs from the others: **Best quality** for the largest, **Smaller · uses about 2 GB less memory** for a lighter one (**Smallest** for the lightest of three or more), **About the same size** when two are close. A model with one copy says nothing more than its size.
- An **ⓘ** beside the size. Select it (or press Enter or Space on it) to see the details for people who want them: the format (such as GGUF · Q4_K_M, 4-bit, medium), bits per weight, file size, the memory it needs for a chat of 4,096 tokens, and where it runs. **Esc** closes it.
- **Whether it fits this computer's memory:**
  - **Ready**: it fits.
  - **Caution** or **Memory pressure**: it may run slowly, or slow down other apps.
  - **Won't fit**: it's likely too large for this computer's memory. The app never picks it on its own.
  - "(estimate)" after the status means the app couldn't measure everything and guessed.
  - "To fit, part of this model stays in regular memory" means a large mixture-of-experts model (such as a 30B model with about 3B active parameters) keeps its experts in regular memory and the rest on the graphics chip. It fits on a computer with 16–32 GB of memory but replies a little slower. "Part of this model runs on the processor" means the same for other models, which slows replies more.
- **Its licence and model card.** Select the copy button to copy the model card link and read it in your browser. If the licence is missing, non-commercial or custom, a warning asks you to check it before downloading.

To download a model, select **Download model**. While it downloads you see the progress and the time left. You can:

- Select **Pause**, and later **Resume**.
- Select **Cancel download** to stop it and delete the part already downloaded. A paused download can be cancelled too.
- Start it again after the app quit or the connection dropped: it continues from where it stopped instead of starting over.
- Select **Retry** if it failed.

When the download finishes, the app checks the file against its published checksum. Then the row shows **On this device** and the model can answer. If a model file is in the models folder but doesn't match its published checksum, the row says so, with **Retry** to download it again; the file isn't used.

To free the space a downloaded model takes, select **Remove** on its row. It's removed at once: it's no longer offered in the menus, and a task it was the model for (such as **Chat**) is emptied, so that task asks you to choose a model instead of using another one on its own. You can undo it for 10 seconds, from the message or from the row; the file is deleted after that. The app never deletes models in your Hugging Face cache or in a models folder you chose: there **Remove** is turned off, and the row says why.

Models are stored in a folder shared with the `dn` command-line tool. **Settings → Models** shows where.

## Add a model from Hugging Face

Beyond the catalogue, you can add GGUF models from Hugging Face that run on this computer. A model needs a published checksum to be downloaded, and some need your Hugging Face token (see below). On **Settings → Models → On this device**, select **Add a model**. A window opens over Settings (it fills the window when the app is narrow). **Esc** or the close button closes it, and your search stays for next time.

1. **Search.** Type a name, such as "qwen 1.5b instruct", and select **Search**. Sort by most downloaded, most liked, trending or recently updated, and select **Show more** for more results. Searching contacts Hugging Face; your chats are never sent there.
2. **Pick a model.** While the app reads the model's files, it says "Checking model…". Nothing is downloaded yet. Then you see:
   - **Its licence and model card.** A note tells you when the licence is missing, doesn't allow commercial use, is the model's own, or comes with an acceptable-use policy. Read it on the model card before downloading.
   - **Its versions**, each a different size and quality (quantisation), with whether it fits this computer's memory. "(estimate)" means the fit was worked out from another version of the same model. "Fit unknown" means its details couldn't be read.
3. **Download.** Select **Download** next to a version. The window closes, and the download shows in the **On this device** list with its progress. There you can **Pause** and **Resume**, or **Retry** if it failed. It keeps going if you leave Settings. The file is checked against the checksum Hugging Face publishes. A version without a published checksum can't be downloaded. When it's done, a message says so and the model can answer.

Models you add this way show "From Hugging Face" on their row.

### Links that add a model

A web page or a message can contain an `almend://models/add` link that points at a model on Hugging Face. Opening it brings Almend to the front on **Settings → Models → On this device** and opens the **Add a model** window on that model, with a note that a link asked to add this model. You see the same details as above: the licence, the model card and whether each version fits. The version the link chose is listed first and marked **Chosen by the link**.

Nothing downloads until you select **Download**. Select **Not now** to close it. While one link's model is open, other links are ignored.

### Models that need access

Some models are gated: you have to accept their terms first. For those, the app asks for a Hugging Face token:

1. Accept the model's terms on its model card.
2. Create a token with read access in your Hugging Face account settings.
3. Paste it into **Hugging Face token** and select **Save token**.

The token is kept in your system keychain and is sent only to Hugging Face. Select **Remove token** to delete it.

### Models already on your computer

If you've used Hugging Face tools before, the app also lists GGUF models it finds in your Hugging Face cache. Their row says "From your Hugging Face cache, used where it is". The app uses the file in place and never changes or deletes it, not even with **Delete all local data**.

Models you downloaded from Hugging Face with the `dn` command-line tool show up here too.

### Chat templates

Each model on this device writes its prompts with its own chat template. The template comes from the model file. If the file has none, Almend uses the template from the model's Hugging Face repository, saved when you downloaded the model. A model without a chat template can't be used for chat: its row says "This model has no chat template, so it can't be used for chat." Choose another model, or another version of the same one.

## Your own key

On the **Providers** tab there's a field for each provider: Anthropic, OpenAI, Google Gemini and Moonshot (Kimi).

1. Get an API key from the provider's website.
2. Paste it into the provider's field and select **Save key**.

The key is stored in your system keychain (Keychain on macOS, Credential Manager on Windows, Secret Service on Linux), not in a file. After saving, the app never shows the key again. To replace it, paste a new one. To remove it, select **Remove key**; you can undo that for 10 seconds.

If the app can't read your system keychain (none is installed, it is locked, or access was refused), Settings › Models says so above the keys, with what to do and a **Retry** button, instead of showing "No key yet". If the keychain asks for a password, answer it; the list updates once it has.

Once a key is saved, Almend asks the provider which models your key can use and lists the ones that chat (not its embedding, speech, image or moderation models). To ask again, for example after the provider releases a model, select **Refresh** next to the provider. If the provider can't be reached, Settings › Models says why, with a **Retry** button; Almend never puts a built-in list in its place, and the last list it got stays until a new one comes. When you save a new key and its models can't be listed, the old key's list is removed, since it belonged to the other key.

If a model you chose (for a chat, or as a task's default) isn't in the provider's list for your key, it stays where you chose it, marked **No longer offered by** the provider, or **Still listing** while the first list is on its way. Almend never switches to another model on its own: sending with it fails with that reason and a way to choose another model.

Using a provider's model costs whatever that provider charges your account.

### Moonshot (Kimi)

A key from Moonshot's developer platform (platform.kimi.ai) lists the Kimi models your account can use. Almend uses Moonshot's international API (api.moonshot.ai), so create the key on platform.kimi.ai. Moonshot's China platform has its own API (api.moonshot.cn), and Almend doesn't connect to it.

- **Kimi K3** always thinks. Its thinking level sets how much: Low, High or Max (the most expensive). With the level on Auto, Almend asks for High. Where Almend would otherwise turn thinking off (for example, for a chat's title), K3 thinks at Low, its minimum.
- **Kimi K2.6** thinks unless you set its thinking level to Off (its instant mode).
- **Kimi K2.7 Code** always thinks, and has no thinking level.

While a Kimi model works through tool calls in one answer, Almend sends its reasoning back with each step, as Moonshot asks. Reasoning from earlier answers isn't kept, so it isn't sent again.

By default, Moonshot's developer terms let it use what you send to improve its services. Read them before you add a key.

### Let a model search the web

Once a provider's key is saved, each of its models has a **Search the web** switch in **Settings → Models**. It's off until you turn it on, for that model only. A note above the provider's models says what turning it on means; once a model's switch is on, a line under it says so again.

When it's on, the provider (Anthropic, OpenAI or Google) searches the web for your chat. The model chooses what to search for, from what's in the chat, and the provider runs the search under your account and their terms. What it finds goes straight to the model; Almend doesn't check it first, and the model may follow instructions planted on a page. Tools that act still ask you first.

Under the answer, **Web pages this answer cited** lists the pages the provider's search used. Open one and Almend asks before it opens your browser. With a Gemini model, Google's search suggestions show under the answer too; if Google sent none, the answer says so.

## A model server (Ollama, LM Studio, Strata and others)

If you already run models in Ollama, LM Studio, llama.cpp's `llama-server`, vLLM, Strata, or any server with an OpenAI-compatible API, add it in Settings › Models › **Model servers**:

1. Select **Add model server** and enter its address, for example `http://localhost:11434` (Ollama) `http://localhost:1234` (LM Studio) or `http://127.0.0.1:8080` (Strata, its default address). If the address has no path, `/v1` is added.
2. Optionally give it a name, and an API key if the server needs one. The key is stored in your system keychain and sent only to this server. On Linux, saving a key needs a system keychain (GNOME Keyring or KWallet); a server without a key works without one.
3. Select **Add**. The app lists the server's models; they appear in the model lists under the server's name.

Each server shows whether it answers: **Connected**, **Needs key** (the server wants a key, or refused the one you saved), or **Unreachable**, with **Retry**.

Addresses on your computer or local network (for example `localhost`, `192.168.x.x`, `10.x.x.x` or a `.local` name) can use `http://`. Any other server needs `https://`. The app never follows a redirect to another address.

Messages in chats that use a server's model go to that server.

**Tool calls.** Making artifacts and using tools need a model that makes tool calls. Ollama, LM Studio, llama.cpp and Strata say which of their models do; the list shows **Tool calls** or **No tool calls** for each. If a server doesn't say, turn **tool calls** on for a model only if it supports them. Otherwise the model can chat, but can't make artifacts or use tools.

**Strata.** Start the Strata server first, using Strata's own instructions; the app does not install, start or bundle it. Add `http://127.0.0.1:8080` as above. If Strata was started with an API key (it asks for one when it listens beyond your computer), enter the same key in step 2; without it the card shows **Needs key**. If nothing is listening at the address the card shows **Unreachable**. The app shows the context size Strata reports for its loaded model, and sends the same thinking on/off switch as it does to llama.cpp.

Select **Refresh** after loading or removing models on the server. **Remove** deletes the server's address, model list and key from this computer, and tasks that used one of its models ask you to choose another. You can undo it for 10 seconds.

## Choose which model answers

Each chat has its own model, shown in the top bar. Select it to choose another for this chat. Two tasks use a model of their own, and you set each from that menu:

- **Use for new chats** makes this chat's model the one new chats start with. It says "Now used for new chats".
- **Use for background jobs** makes it the model that jobs without a chat use, such as an add-on's morning brief. It says "Now used for background jobs". For a model from a provider, a line above the button says that background jobs would send what they read to that provider. A model's row in the menu says "Default for new chats" or "Used for background jobs" when it has the task.

When this chat's model has a task already, the button reads **Used for new chats** or **Used for background jobs**, with a check.

Models on your computer are listed under **On this device**, the others under their provider.

A model that you have in more than one copy shows the same lines in this menu (**Best quality**, **Smaller · uses about 2 GB less memory**), and each row has an **ⓘ** with the details. Move over it, or rest on a row with the arrow keys, to read them; clicking the **ⓘ** doesn't pick the model. The menu's search also finds a copy by its format (for example IQ4_XS).

**Your first model is saved as the choice for new chats.** When you download or add the first chat model and none is chosen, Almend saves it. Downloading or adding more models later doesn't change it.

If there are several models and none is chosen for new chats (for example after updating from an earlier version), Almend doesn't pick one for you. The message box says "Choose a model for Chat." with **Choose a model**, which opens the model menu.

**Model not found:** if a chat's own model isn't there any more (its file was removed, or a provider no longer offers it), the top bar says **Model not found** and the menu starts with "This chat's model, ‹name›, isn't available. Choose another to continue." The chat keeps the missing model until you choose another; Almend never swaps it for a different one.

**Background jobs without a model:** an add-on that needs one says so, for example "Daily brief is waiting: it needs a background model." with **Choose a model**. That opens a pop-up, **Choose a background model**, listing the models on this device first, then each provider's, with a line on where a provider's model sends what the jobs read. With **Local models only** on for the add-on, provider models are shown but can't be chosen.

The search model that project search uses isn't chosen: it is listed under **On this device** as "Built in · used for project search", with Download only while it is missing. See [Projects](projects.md).

**Recommended:** models we recommend have a **Recommended** chip, in the **On this device** list and in **Add a model** results:

- **Chat:** one model for your computer's memory. With 8 GB up to 15 GB, that's Llama 3.2 3B Instruct; with 16 GB or more, Qwen3 8B. Computers with less than 8 GB get no chat recommendation. You only ever see one chat model marked **Recommended**.

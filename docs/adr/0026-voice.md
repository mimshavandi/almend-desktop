# ADR-0026: Voice: local speech by default, push-to-talk first, the Node as the voice engine for the phone and the gadget

**Status:** Accepted (owner, 2026-12-11). Nothing here is built yet; the screens in §11 go to the owner before any code. · **Date:** 2026-12-11 (accepted 2026-12-11) · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0011](0011-model-sources.md), [ADR-0014](0014-almend-node.md), [ADR-0016](0016-almend-relay.md), [ADR-0019](0019-iphone-app.md), [ADR-0020](0020-agent-runtime.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0025](0025-node-is-a-role.md) · **Issue:** #689 (the wearable gadget)

## Context

People want to talk to Almend, and to hear it answer: while their hands are busy, while they walk, or because typing is hard for them. The wearable gadget in #689 needs voice to be useful at all: it has a microphone, a speaker, a small screen and a few buttons, and no model runs on it.

Three things shape the design:

1. **Speech is content.** What a person says is as private as what they type, and a recording is more private still: it carries their voice, the room and other people. What Almend reads aloud can be mail from a connected service.
2. **The Node is not a streaming server across the internet.** The Relay is store-and-forward with per-message and rate caps (ADR-0016 §5, Amendment B), and ADR-0014 §4a already refuses to stream a model through it. A live conversation needs a direct path.
3. **The owner's reuse-first rule.** Use existing open-source engines and the platforms' own audio features; read every licence from its source; say why anything is not reused.

## Decision

### 1. Four stages, each usable on its own

| Stage | What the person does | Where |
|---|---|---|
| **1. Dictation** | Presses the mic button (or holds a key), speaks, and gets text in the composer to check and edit. Nothing is sent until they press Send. | Desktop |
| **2. Read aloud** | Presses "Read aloud" on an answer; a Stop button stops it at once. | Desktop |
| **3. Conversation** | Starts a hands-free conversation. Almend listens, answers aloud, and stops talking when the person starts (barge-in). It ends with a button, a key, or after a silence. | Desktop; phone on a direct path |
| **4. Voice on the Node** | The phone and the gadget send speech to the Node and get text and audio back. | Node (For teams) |

Stages are numbered by feature; they are built in the order in Rollout (stage 4 before stage 3). Each stage ships behind a setting and is measured (§8) before it is on by default. A later stage never changes what an earlier one does.

### 2. Engines: local by default, reused, licences read from the source

All licences were read from each project's own licence file or model card on 2026-12-11. Speeds are targets until ADR-0003's benchmark harness measures them on the 8, 16 and 32 GB reference machines; no figure from a README is quoted as ours.

#### 2.1 Speech to text: whisper.cpp

- **whisper.cpp** (MIT). It is built on ggml, the same tensor library as llama.cpp, with Metal, CUDA, Vulkan and CPU paths, so it fits our engine stack (ADR-0003). Rust bindings: **whisper-rs** (Unlicense).
- **Weights:** OpenAI Whisper (MIT) and distil-whisper (MIT), in ggml format, quantised.
- **One ggml, not two.** whisper.cpp and llama.cpp each carry their own copy of ggml. Linking both into one program risks clashing code. Before building (see "Check before building"), we prove one of: both built against one shared ggml, or whisper.cpp built from the same ggml commit as our llama.cpp. If neither works, whisper.cpp runs as a separate process from the same binary, not a separate install.
  - **Amended (2026-12-11):** whisper.cpp runs in a separate bundled helper binary, `almend-whisper`, because whisper.cpp and llama.cpp can't share one ggml in a single binary. whisper-rs-sys has no option to use an outside ggml, and a test build linking both reported duplicate `ggml_*` symbols and kept one copy silently. The helper is shipped next to the app (signed and notarised with it on macOS), started on the first dictation and stopped after 5 idle minutes, and ends with the app. It reads one clip at a time from its input, framed with a length cap, and answers with text; the app passes it the model paths, it opens them read-only, and it has no network code. On macOS it runs under a deny-by-default sandbox profile (no network; reads only the system libraries, itself and the two model files). Linux and Windows confinement and GPU use under the macOS profile are tracked in #828.
- **Voice activity detection (VAD: telling speech from silence):** whisper.cpp's own Silero VAD support, if it is in the version we pin; otherwise Silero VAD (MIT) through whisper.cpp's ggml path. We do not add ONNX Runtime for VAD alone.

| Model (quantised) | Download | Memory | Suggested for | Languages |
|---|---|---|---|---|
| base (q5_1) | ~60 MB | ~0.4 GB | 8 GB machines, the gadget's fast replies | multilingual |
| small (q5_1) | ~190 MB | ~0.9 GB | 8 and 16 GB, default for dictation | multilingual |
| large-v3-turbo (q5_0) | ~574 MB | ~1.6 GB (est.) | 16 and 32 GB, and the Node | multilingual |
| large-v3 (q5_0) | ~1.1 GB | ~3.9 GB | 32 GB, best accuracy | multilingual |

Sizes are from the published ggml files; memory figures are whisper.cpp's own estimates. Whisper covers about 99 languages, with quality varying widely; the catalogue shows the measured word error rate for the languages we test.

**Latency targets** (to be measured): dictation text appears within 1.5 s of the person releasing the button for a 10-second clip on the 16 GB machine with `small`; on the 8 GB machine within 3 s with `base`. Stage 3 uses streaming partial results so the first words show while the person speaks.

#### 2.2 Text to speech: the system's voices first, Kokoro as the better local voice

- **The operating system's own voices** for stage 2: AVSpeechSynthesizer on macOS and iOS, Windows' speech synthesis (WinRT), and speech-dispatcher on Linux where it is installed. They cost nothing to download, cover many languages, run locally, and are what screen-reader users already know. The UI names which voice speaks. On Linux without speech-dispatcher, read aloud says so ("No system voice is installed") and offers the Kokoro download; it does not fail silently.
- **Kokoro-82M** (weights Apache-2.0) as the optional, more natural local voice, downloaded from the catalogue. It first turns text into sounds (phonemes) with misaki (Apache-2.0). For unknown words misaki falls back to **espeak-ng, which is GPL-3.0**. Almend is PolyForm Shield (ADR-0017) and cannot link GPL code. So we use Kokoro only without espeak-ng: misaki's dictionary path, and only for the languages where it covers words without espeak-ng. Other languages use the system voice.
- **How it runs:** Kokoro needs an ONNX runtime (ort, MIT/Apache-2.0) or a ggml port. We prefer a ggml port if one exists and is maintained when we build; otherwise ort, as one new dependency for the lead and owner to approve (§12).
- **Not reused: Piper.** The maintained Piper (piper1-gpl) is GPL-3.0 and needs espeak-ng (GPL-3.0); the MIT original is archived. Several Piper voices also carry non-commercial dataset terms. Running it as a separate GPL program is possible but is not done (§13, Q6).

**Latency target:** the first audio of an answer starts within 400 ms of its first sentence being generated (sentences are spoken as they finish; Almend does not wait for the whole answer).

#### 2.3 Echo cancellation and audio capture

- **Capture in the app's own window** with the browser's own audio stack: `getUserMedia` with echo cancellation, noise suppression and automatic gain on. WKWebView and WebView2 use the platform's or WebRTC's echo canceller, so the app adds no audio code for it. The mic permission is the OS's, asked by the webview.
- **Only the app's own screens get the mic.** Media permission requests are refused for every other origin: artifacts, add-on views and any page in a webview (WKUIDelegate media capture on macOS and iOS, WebView2's PermissionRequested on Windows, WebKitGTK's permission-request on Linux). Tested on each platform.
- **Where the webview can't (Linux WebKitGTK, the Node):** WebRTC's audio processing (AEC3) through the webrtc-audio-processing crate (BSD-3-Clause), a new dependency to approve (§12). The gadget relies on push-to-talk, and it never listens while it speaks, so it needs no echo canceller.
- **Audio on the wire** (phone and gadget to Node): Opus (BSD-3-Clause), 16 kHz mono, about 16 kbit/s. The ESP32-S3 can encode Opus. A new dependency on the Node side (§12).

#### 2.4 Models come from the catalogue

Speech models are catalogue entries like chat models (ADR-0011): a commit-pinned Hugging Face repo, the file's SHA-256 from its LFS metadata, the licence shown with a link to the model card before download, and a fit check against the machine's memory. Only formats that can't run code are accepted: ggml or GGUF, ONNX, safetensors or raw arrays; never pickle (`.pt`) files. Where upstream ships only pickle (some Kokoro voices), the voice is converted once, reviewed, and published with our own hash. The parsers are fuzzed. A voice model with a non-commercial or missing licence is shown with the same warning as a chat model. Nothing downloads without the person's click. The catalogue's first entries: Whisper `base`, `small` and `large-v3-turbo` (ggml, quantised), and Kokoro-82M with its voices. No model ships inside the installer.

### 3. Optional cloud voice, with the person's own key

A person may choose a cloud speech provider (a provider's speech-to-text, text-to-speech or realtime voice API) with their own key, like a cloud chat model.

- **Off by default.** Choosing one asks once, naming the provider, linking its terms and saying what it keeps and for how long. Speech to text and reading aloud are asked separately: "Send your voice to ‹provider› to turn it into text?" and "Let ‹provider› read answers aloud?". The provider's name is shown next to the mic and the read-aloud button while it is in use.
- **Connected-service content never goes to a cloud voice without consent.** Text that carries an origin (ADR-0022), such as an answer built from Gmail, is spoken only by a local voice by default.
  - Consent is per origin **and** per voice provider, asked separately from the chat model's consent (ADR-0022 §4 covers the cloud chat model, not a voice).
  - It is offered only for providers whose terms exclude training (ADR-0022 §7 rule 10).
  - The voice code calls the same locality and consent check before any network call; the UI is not the only guard. A test joins ADR-0022's tests.
  - Without consent, read aloud uses the local voice and says so: "Using the local voice because this answer includes Gmail content".
- **Speech the person dictates** follows the chat's rules: a chat set to local models only, or a chat holding connected-service content without that consent, uses local speech to text.
- **Realtime voice APIs** (speech in, speech out, the provider's own model) are a cloud chat model as well as a voice: they fall under every cloud-model rule (their session context goes through the context assembler), and they get no tools that act (sends, deletes, payments) in this ADR. Approvals stay on screen (§4.4).
- **No silent fallback.** If the chosen cloud voice fails, Almend says so and offers the local voice; it does not switch on its own.

### 4. Privacy and security rules

#### 4.1 The microphone

- **Only on an explicit action:** a click, a held key, the gadget's push-to-talk button, or starting a conversation. Almend has **no wake word** in this ADR: nothing listens all the time.
- **A visible indicator while the mic is open:** a red mic mark with a level meter in the window, a menu-bar or tray mark that stays visible when the window is hidden, on the phone's screen and on the gadget's screen or LED, plus the operating system's own indicator. In a conversation, a "Listening" label and the time open.
- **OS permission prompts** on every system: macOS and iOS (`NSMicrophoneUsageDescription`: "Almend uses the microphone only when you press the mic button."), Windows (the Microphone privacy setting), Linux (PipeWire and portal permissions where present). If permission is refused, the mic button says how to allow it in the system's settings and does nothing else.
- **The mic closes** when the person stops; when the window loses focus during dictation (a setting, on by default, announced as "Microphone off: window lost focus"); after 60 seconds of dictation; after 30 seconds of silence in a conversation; and after 30 minutes of conversation. The time limits are settings, and a warning comes 5 seconds before ("Closing mic in 5 s"), so people who pause to think aren't cut off.
- **Fixed announcements** for screen readers and the indicator's label: "Microphone on", "Microphone off", "Listening", "Speaking".

#### 4.2 Audio is not kept

- **By default no audio is stored** anywhere: it lives in memory until it is turned into text, then is discarded. Transcripts are stored as the chat's messages, like typed text.
- **Retention options** (Settings › Voice): "Don't keep recordings" (default), "Keep recordings for 24 hours" (to re-check a dictation), "Keep recordings until the chat is deleted". Kept recordings are stored encrypted with the chat and follow ADR-0022: a recording in a chat that later carries an origin follows that origin's rules. Recordings are never synced to other devices or the Node, and never go through the Relay.
- **Read-aloud audio** is never stored.
- **Audio buffers** are zeroed after use and left out of crash reports.
- **Logs and traces** (ADR-0014 §8, ADR-0020 §8) hold durations, counts and engine names only: never audio, transcripts or spoken text.

#### 4.3 Transcripts are untrusted input

A transcript is what the speech engine heard, not necessarily what the person meant, and it can contain words from the room, a video playing nearby, or a recording made to steer Almend.

- In dictation the person sees and edits the text before it is sent (stage 1 never sends by itself).
- In a conversation the transcript is shown as it is heard and is treated as the person's message, but **never as approval** (§4.4).
- **A turn that came from voice** in a conversation or from the gadget can't call tools that send data out (a web fetch, a tool server that writes) or write memory without an on-screen OK, unless the person allows that tool for voice in Settings › Voice. Read-only local tools still run. This limits what speech from the room can make Almend do.
- Audio that the agent reads from a tool, such as a voicemail or a meeting recording, is transcribed and then handled as untrusted content with its source (ADR-0020 §2.4), like any tool result.

#### 4.4 Voice never approves high-risk actions

- Saying "yes", "send it" or "go ahead" never approves a held action. Approvals for sends, deletes, payments, invitations and anything `approval_required` (docs/security/mcp-tools.md) need an **on-screen confirmation** on the desktop, or the phone's signed approval with Face ID (ADR-0019 §4).
- During a conversation, a held action is read aloud as "This needs your OK on screen" (a setting adds the details, such as the recipient, for private places), and the approval card ("Confirm send to ‹recipient›") appears on screen with every argument, as it does today.
- Voice may **deny** or **cancel** ("stop", "cancel", "don't"), because refusing can't cause harm.
- The gadget never approves high-risk items (§6.3).

#### 4.5 Prompt injection through audio

Threats: hidden or ultrasonic commands, speech from a nearby speaker or call, and adversarial audio crafted to transcribe as an instruction. Mitigations: push-to-talk and explicit start (no ambient listening); the transcript shown before or while it is used; no approval by voice; and tools that act still asking on screen. Whisper is not hardened against adversarial audio; we don't claim it is. There is no speaker verification either: anyone who can press the button or speak to an open conversation is heard as the person.

#### 4.6 The Node's audio over the Relay

- **On a direct path** (same network, or a path the person opened, ADR-0014 §4a) audio streams over the paired connection (mutual TLS 1.3 with each device's pinned key, ADR-0014 §2). This is the only path for stage 3 on the phone.
- **Through the Relay**, audio goes as **one clip per turn** (push-to-talk), at most 30 seconds. Clips are not Amendment B calls (a call's inner message is at most 16 KiB): they get their own purpose, `dn-voice-clip v1`, in a Relay amendment (§12).
  - Each clip is sealed with HPKE to the Node's X25519 key from the device list, as calls are (ADR-0016 Amendment B).
  - Every turn sends the **same number of fixed-size sealed chunks** whatever its length, so the Relay can't tell how long the person spoke. Answer audio is padded the same way.
  - Each clip carries a signed nonce and an id; the Node refuses a nonce it has seen and runs a turn once (ADR-0016 B5).
  - The voice mailbox's messages expire within one hour, so a stale question is never answered later.
  - The Relay still sees when a turn happens and how often; §10 says so.
  - Until the amendment is accepted, voice works only on a direct path and the UI says so.
- **No live conversation through the Relay.** A store-and-forward mailbox with per-message caps can't carry barge-in. The phone and gadget show "Hands-free needs a direct connection to your Node. Push to talk still works".

### 5. Accessibility

- **Screen readers and voice together:** read aloud uses a separate audio channel and pauses when the screen reader speaks (the platforms' ducking); the mic button and its state are announced ("Microphone on", "Listening"); the indicator has a text label as well as a colour.
- **Captions:** in a conversation, what Almend says is shown as text as it is spoken, and what the person says is shown as it is heard. Text is the record; audio is never the only output.
- **Keyboard:** dictation is Ctrl+Shift+Space on Windows and Linux and Cmd+Shift+Space on macOS (hold to talk, or press to start and stop); read aloud and stop share one shortcut. All are rebindable and checked against screen-reader keys (VoiceOver's Ctrl+Option, NVDA's and JAWS's Insert). Every voice control is reachable without a pointer.
- **Every voice feature has a typed or on-screen alternative.** Whisper may mishear accented or impaired speech; dictation is always shown for editing first, and a conversation can switch to typing at any time.
- **A "Thinking" state** with a short chime (and a vibration on the gadget) while the model works, so a person who can't see the screen knows it hasn't stopped.
- **The gadget in a loud place:** every state has a vibration pattern and screen text; nothing relies on sound alone. A "Repeat answer" button plays the last answer again.
- **Speed and voice:** speech rate and voice are settings, and the system's accessibility speech rate is honoured by default.

### 6. Where it runs

#### 6.1 Desktop

Everything runs locally: capture, speech to text, the model, text to speech. Stages 1 to 3. Free (§9, if the owner agrees).

#### 6.2 Phone

The phone runs no models and holds no chats (ADR-0019 §1). It captures audio, sends it to the Node, shows the transcript and the answer, and plays the answer's audio. Voice transcripts and answers live on the phone in memory only: they are not stored and are cleared when the voice screen closes. The chat itself lives on the Node. On iOS it may also use the system's voice to read answers aloud locally; this keeps connected-service text on the phone instead of sending audio back. Dictation on the phone uses the Node's Whisper, not the iOS dictation service, so speech doesn't go to Apple unless the person chooses the keyboard's own dictation themselves.

#### 6.3 The gadget (#689)

A thin client: push-to-talk audio up, text and audio down, through its Node. Where #689 says the gadget streams audio, this ADR governs: through the Relay it sends clips (§4.6). Its limits come from #689 and are enforced by the Node, not trusted from the gadget:

- **Required hardware security:** ESP32-S3 flash encryption and secure boot v2 in release mode with JTAG off, or the equivalent; a mic LED that is on whenever the mic is.
- It can ask questions, hear and see answers, get notifications, and approve **only low-risk items** on a gadget-safe list that the person sets in Settings › Node, keyed by tool and argument rules. Gadget approvals are refused when the Node accepts only presence-bound keys (ADR-0013 §9.4).
- **By default its questions read no connected-service content and no memory**; the person can add origins to its scope. Its answers can be heard by anyone nearby. Sends, deletes, payments and every `approval_required` action stay on the desktop or phone.
- It never gets the group key, chats, memory or connected-service content beyond the answer to its own question. An answer that carries an origin is spoken by the Node's local voice only.
- It has its own device key, is listed and revocable like any device, and has its own scope on the Node, so revoking it ends its voice at once and cancels its pending items.
- No wake word, no camera (#689).

#### 6.4 When the Node is offline

- The phone and the gadget say so at once: "Can't reach your Node. Voice needs it to work" with "Last seen ‹time›" (ADR-0014 §4). They don't record a clip to send later by default: a question asked now and answered hours later is rarely wanted, and a stored clip is more data at rest.
- The desktop's own voice (stages 1 to 3) never needs the Node.
- A laptop that holds the Node and is asleep is offline (ADR-0025 §2); the message says that too.

### 7. Barge-in and echo

- **Barge-in:** while Almend speaks, the mic stays open with echo cancellation; VAD on the cleaned signal detects the person's voice, stops playback within 200 ms, drops the rest of the answer's audio, and keeps the full answer as text. The model's generation is cancelled only if the person's new words are a new question; otherwise the text answer finishes on screen.
- **Echo:** handled by the platform's or WebRTC's echo canceller (§2.3). With headphones, barge-in is simple; with speakers on a laptop, the canceller does the work. If the echo canceller isn't available, stage 3 asks the person to use headphones or push-to-talk, and says why.
- **False barge-in** (a cough, a door): VAD needs at least 300 ms of speech before it stops playback; the threshold is a setting.

### 8. Latency targets and how they are measured

| Stage | Target (16 GB reference machine) | 8 GB machine |
|---|---|---|
| 1. Dictation: release to text | ≤ 1.5 s for a 10 s clip | ≤ 3 s |
| 2. Read aloud: first sentence generated to first audio | ≤ 400 ms (system voice ≤ 200 ms) | ≤ 800 ms |
| 3. Conversation: end of speech to first audio (includes VAD's 500–800 ms end-of-speech pause) | ≤ 2 s with a fast local model | ≤ 3.5 s |
| 3. Barge-in: speech start to silence | ≤ 200 ms | ≤ 300 ms |
| 4. Phone on a direct path: end of speech to first audio | ≤ 2 s | – |
| 4. Through the Relay: end of clip to text answer | ≤ 6 s typical; the Relay can delay (ADR-0016 B6) | – |

The benchmark harness gets a voice suite: word error rate on a fixed set of recordings per language we list, and these latencies per hardware tier, cold and warm. A stage turns on by default only when it meets its target.

### 9. Free or For teams

Decided by the owner: **local voice on the desktop (stages 1 to 3) is free**; **voice through the Node (stage 4, phone and gadget) is For teams**, because the Node is For teams (ADR-0025 §9). Cloud voice with the person's own key is free on the desktop, like cloud chat models. See §13, Q1.

**Amendment (decided by the owner, 2026-12-17; [ADR-0030](0030-open-model-link-host.md) §3, O1):** an app paired through Open Model Link on the same network may use the host's voice models without For teams. This exception covers same-network app pairing only; the rest of this section is unchanged.

### 10. Threat model

| Threat | Mitigation |
|---|---|
| The mic is left open or opened without the person knowing | Explicit action only, no wake word; window and menu-bar indicators plus the OS's; timeouts with warnings; a 30-minute cap |
| Recordings leak from disk or a backup | Not stored by default; kept ones are encrypted with the chat and follow its deletion and ADR-0022 |
| Audio or transcripts in logs, traces or crash reports | Never logged; counts and durations only (ADR-0014 §8, ADR-0020 §8) |
| Speech from a nearby speaker or crafted audio injects an instruction | Push-to-talk; transcript visible; never approval; tools that act ask on screen |
| A spoken "yes" approves a send or delete | Voice can't approve; on-screen confirmation or the phone's signed approval |
| Connected-service text read by a cloud voice without consent | Origin check where text is handed to the voice; local voice otherwise, and the UI says so |
| Audio intercepted between phone or gadget and Node | Mutual TLS with pinned keys on a direct path; HPKE-sealed clips through the Relay; the Relay sees sizes and timing only |
| A stolen gadget asks the Node for private data | Device key in the gadget's encrypted flash with secure boot; per-device scope; low-risk approvals only; revocable from any device |
| A model file is swapped or tampered with | Pinned revision and SHA-256 from the catalogue (ADR-0011), hashed in full once per run before the helper loads it. Someone who can write the models folder as the same user is otherwise out of scope, but no cache on disk may stand in for that hash, as one would make it easy to bypass (#834). The hash runs in the background shortly after launch when dictation is on. The hashed file is held open for the run, and before each helper start its identity is compared through the handle and through the path: length, modification and change times, device and inode (Windows: the handle denies writes and deletes, so a feature that removes a speech model must first release it). Any change means hashing again. The helper still opens the path itself, so a same-user writer has a short window between that check and the helper's open; that writer is out of scope |
| GPL code linked into Almend | Piper and espeak-ng not linked; Kokoro only without espeak-ng; `cargo deny` for crates, plus a CI check that fails on any espeak-ng symbol or data file in the build or a catalogue entry; ONNX Runtime built from source or pinned by hash |
| A voice turn from speech in the room runs tools that send data out or write memory | Voice turns need an on-screen OK for those tools (§4.3) |
| Someone else speaks to an unlocked phone or the gadget | No speaker verification (stated); scope limits on the gadget; approvals on screen with Face ID |
| Answers read aloud in public reveal private details | The "needs your OK" line has no details by default; the gadget reads no connected-service content by default |
| The Relay learns when and how often a person speaks | Fixed chunk counts hide length; timing is inherent and stated |
| A clip is replayed or redelivered | Signed nonce and turn id; one run per turn; one-hour expiry |
| An artifact or add-on opens the mic | `Permissions-Policy: microphone=(self)` on the app's own pages and `microphone=()` on every artifact page (the Windows artifact webview's too), with an empty `allow` on artifact frames; a Playwright test checks a frame is refused. The webview libraries don't check the asking page's origin themselves (wry grants on macOS, leaves it to WebView2's prompt on Windows); upstreaming an origin-checked decision to wry is #827 |
| A model file runs code when loaded | No pickle; fuzzed parsers; re-hosted conversions with our hash |
| A cloud voice provider keeps audio | Its retention shown in the consent prompt; off by default |
| Someone's voice recorded without their knowledge (others in the room) | No ambient listening; recordings not kept by default; the indicator is visible to others on the gadget |

### 11. Screens (Design System; to the owner before they are built)

Wording follows the Design System: verb plus noun, sentence case, no full stops on labels.

| Stage | Screens and states |
|---|---|
| 1 | Mic button in the composer (idle, listening with level meter, "Turning speech into text…" with Cancel, permission needed, "No microphone found", "Microphone in use by another app", "Download a speech model" when none is installed, the fit warning when a model is too big); the transcript in the composer, editable; Settings › Voice (speech-to-text model, retention, shortcut) |
| 2 | "Read aloud" and "Stop reading" on each answer; "No system voice is installed" with "Download Kokoro voice"; the voice name; the notice when a local voice is used for connected-service content; Settings › Voice (voice, rate) |
| 3 | Conversation view: captions for both sides, "Listening", "Thinking" or "Speaking" state, "End conversation", the closing-mic warning, the headphones hint, the on-screen approval card during a conversation |
| 4 | Phone: push-to-talk, "Conversation needs a direct connection" notice, Node offline state; gadget: listening, "Didn't catch that", "Too noisy", "Sending…", "Relay slow", thinking, answer, "Repeat answer", Node offline, "Low battery", "Not paired", and the low-risk approval screen, each with its vibration pattern |
| All | Model download cards for speech models (size, licence, fit); the cloud voice consent questions; the provider name beside the mic; "‹Provider› isn't reachable. Use the local voice?" |

### 12. Dependencies and amendments this needs (each approved before use)

- whisper-rs (Unlicense) with whisper.cpp (MIT); shared ggml proven first.
- For Kokoro: ort (MIT/Apache-2.0) and ONNX Runtime (MIT), or a ggml port; misaki's dictionary data (Apache-2.0). No espeak-ng.
- webrtc-audio-processing (BSD-3-Clause) where the webview can't capture with echo cancellation.
- Opus through a Rust binding (libopus: BSD-3-Clause) on the Node and the phone.
- An audio output crate for the Node and CLI if needed (for example cpal, Apache-2.0), only if the webview can't play the audio.
- A Relay amendment: the `dn-voice-clip v1` purpose, fixed chunk size and count, rate caps, and messages that expire within one hour.
- Each goes into `docs/dependencies.md` with its licence, and `cargo deny` keeps GPL out.

### 13. Owner's answers (2026-12-11)

The owner answered every question as recommended.

- **Q1. Free or For teams?** **Decided:** local voice on the desktop is free; voice through the Node (phone, gadget) is For teams.
- **Q2. Order of stages?** **Decided:** dictation, then read aloud, then voice on the Node (push-to-talk, which the gadget needs), then the hands-free conversation last.
- **Q3. Keep recordings?** **Decided:** off by default, with the 24-hour and keep-with-chat options.
- **Q4. Cloud voice at all in the first release?** **Decided:** not in the first release; add it after local voice is measured, with the consent rules in §3.
- **Q5. Can the gadget approve anything?** **Decided:** only items the person marks as low-risk in Settings › Node (for example, "mark as done"); never sends, deletes or payments.
- **Q6. Piper as a separate GPL program?** **Decided:** no; use the system voices and Kokoro without espeak-ng. Revisit only if a language people need has no good voice.
- **Q7. A wake word, ever?** **Decided:** no wake word in this ADR; a later ADR would need its own threat model.
- **Q8. Dictation on the phone through the Node, not Apple's dictation?** **Decided:** yes, so speech doesn't leave the person's devices; the system keyboard's own dictation stays available as the person's choice.

## Words used here

- **Barge-in:** you can interrupt Almend while it speaks.
- **ggml:** the engine library that llama.cpp and whisper.cpp are built on.
- **VAD:** voice activity detection, telling speech from silence.
- **Echo cancellation (AEC3 is WebRTC's):** removing Almend's own voice from what the mic hears.
- **Phonemes:** the sounds a text-to-speech engine says.
- **HPKE:** the standard way Almend seals a message to one device's public key.
- **Store-and-forward:** the Relay holds a sealed message until the other device fetches it; it can't carry a live call.

## Options considered

| Option | Privacy | Quality | Licence fit | Fits our stack | Verdict |
|---|---|---|---|---|---|
| **whisper.cpp for speech to text** | Local | Good, many languages | MIT, weights MIT | ggml, like llama.cpp | **Chosen** |
| Moonshine (ONNX) | Local | Good for English, small | MIT | Needs ONNX Runtime | Later, if whisper is too slow on 8 GB |
| sherpa-onnx | Local | Good | Apache-2.0 | ONNX; its TTS voices bring espeak-ng | Not chosen |
| OS dictation (Apple, Windows) | Often cloud | Good | n/a | Platform-specific | Not chosen: may send speech to the vendor |
| **System voices for read aloud** | Local | Fair to good | n/a | No download | **Chosen** for stage 2 |
| **Kokoro-82M** | Local | Very good | Apache-2.0 (no espeak-ng) | ONNX or ggml | **Chosen** as optional voice |
| Piper | Local | Good | GPL-3.0 code and espeak-ng | ONNX | **Not reused**: GPL; some voices non-commercial |
| Cloud speech APIs with own key | Leaves the device | Very good | Provider terms | HTTP | Optional, with consent (§3) |
| **Webview capture with echo cancellation** | Local | Good | n/a | Already there | **Chosen** |
| WebRTC AEC3 crate | Local | Good | BSD-3-Clause | Native | Where the webview can't |
| Live audio through the Relay | Sealed | – | – | Store-and-forward can't stream | **Not chosen**: clips only |
| A wake word | Ambient listening | – | – | – | **Not chosen** |

## Trade-offs

- **Push-to-talk before hands-free** is less magical but safer and works through the Relay; hands-free comes last and only on direct paths.
- **System voices first** sound less natural than Kokoro, but need no download, cover many languages and are familiar to screen-reader users.
- **No espeak-ng** limits Kokoro to the languages its dictionary covers; other languages use the system voice.
- **Shared ggml** is engineering work up front; a separate process is the fallback, inside the same binary.

## Consequences

- Voice adds no always-on listening and no stored audio by default.
- The gadget gets a clear contract with the Node: clips up, text and audio down, scoped and revocable.
- The Relay needs one amendment for voice clips before stage 4 works away from home.
- The benchmark harness gains a voice suite.

## Check before building

1. whisper-rs and llama-cpp-2 linked into one binary on macOS, Windows and Linux without duplicate ggml symbols (or the separate-process fallback chosen).
2. Whether the pinned whisper.cpp has built-in Silero VAD.
3. A phonemiser for Kokoro with no espeak-ng, and which languages it covers.
4. Echo cancellation from `getUserMedia` in WKWebView, WebView2 and WebKitGTK, measured with laptop speakers.
5. Each voice model's licence read again from its card when it enters the catalogue.

## Rollout

1. Stage 1, dictation on the desktop, with Whisper from the catalogue.
2. Stage 2, read aloud with system voices; then Kokoro as a download.
3. Stage 4, push-to-talk through the Node for the phone (direct path first, then the Relay amendment), then the gadget prototype (#689).
4. Stage 3, the hands-free conversation with barge-in, on the desktop, then on the phone on a direct path.
5. Cloud voice, after local voice is measured (Q4).

## Action items (to be filed as issues)

- Spike: one ggml for whisper.cpp and llama.cpp (Check 1, 2).
- Voice benchmark suite: word error rate and latency per tier.
- Stage 1: dictation (capture, Whisper, composer, Settings › Voice, catalogue entries).
- Stage 2: read aloud with system voices; Kokoro download and phonemiser (Check 3).
- Relay amendment: the voice mailbox.
- Stage 4: Node voice endpoint, phone push-to-talk, gadget scope.
- Stage 3: conversation, barge-in, echo (Check 4).
- Design System screens for each stage (§11), to the owner first.
- Gadget hardware: flash encryption, secure boot and the mic LED as firm requirements (#689).

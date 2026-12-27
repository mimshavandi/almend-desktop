# ADR-0045: Shared load: a person's own computers share model work

**Status:** Proposed · **Date:** 2026-12-27 · **Amends:** [ADR-0014](0014-almend-node.md) §4a (computers other than the Node may listen, for shared load only) and §5 (a chat's local model may run on another of the person's computers) · **Extends:** [ADR-0025](0025-node-is-a-role.md), [ADR-0032](0032-inference-queue.md) (§1, §3: remote work on a helper) · **Related:** [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md), [ADR-0016](0016-almend-relay.md), [ADR-0019](0019-iphone-app.md), [ADR-0020](0020-agent-runtime.md), [ADR-0030](0030-open-model-link-host.md), [ADR-0035](0035-shared-spaces.md), [ADR-0042](0042-two-licences-one-repository.md) · **Issue:** #1748

This is a design. Nothing is built until it is accepted, and the website doesn't describe it until then.

## Context

Many people own more than one computer: a laptop they carry and a desktop or Mac mini that stays at home, often idle. Today each computer answers only its own requests:

- a small laptop can't run the model the person wants, or runs it slowly and hot, while the desktop next to it is idle;
- the Node can use a paired desktop's model while that desktop is awake, for a chat, job or add-on slot that names it (ADR-0014 §5), and nothing else can;
- the phone runs no models (ADR-0019 §1).

The inference queue (ADR-0032) already decides, on one computer, what runs next, by tier, memory and fairness. This ADR lets the computers of one **device group** (ADR-0014 §2) offer their models to each other, so that a chat turn runs on the computer best placed to answer it.

## Decision

### 1. Terms

- **Requester:** the computer where a request starts, usually the one the person is typing on.
- **Helper:** another computer of the same device group that offers some of its models and has agreed to take work (§3).
- **Shared load:** the feature as a whole. It is off until the person turns it on, on each helper (§3).
- **Model file:** a model in the GGUF format that `dn-inference` loads, at one quantisation (the precision its weights are stored at). Two copies are the same model file when their SHA-256 hashes match.

### 2. Who can take part: the device group, and nothing else

- **Only computers of the same device group** take part: the person's own desktops, laptops and a headless Node (ADR-0014 §2, ADR-0025). The membership chain says who they are. No Almend server is involved, and no list of helpers exists anywhere else.
- **Every computer in the group already holds the group key** and can read the person's synced chats (ADR-0014 §3). A helper sees the prompts it serves (§5), which are content of the same kind it already holds. That is why the trust boundary is the device group.
- **Phones don't take part.** A phone is a member without the group key (ADR-0019 §3) and runs no models. Requests that come from a phone or from a paired app (ADR-0030) are left to phase 2 (§12), which amends ADR-0030 in its own ADR.
- **Other people's computers are out of scope.** Members of a shared space (ADR-0035) are different people: a helper would see a colleague's prompts, which is a new trust decision. Team helpers are left to a later ADR (§12, O2).
- **Removal takes effect on each computer when it holds the `Remove` entry** of the membership chain (ADR-0014 §2). So that a computer with an old copy of the chain can't keep using a removed one, every capacity notice and every call carries the sender's chain head. A computer refuses a peer whose chain head is behind its own, and fetches the newest chain from the Node before its first call to a helper in a session.

### 3. Each helper agrees, on itself, with its own limits

- **Off by default on every computer.** "Let my other computers use this one" is a setting kept **on the helper itself** (a setting of **device** scope in `docs/design/dn-sync.md`: it never syncs). It is set in Settings › Devices on the This computer card, or on a headless Node with `dn node share` on that machine. Another member can't turn it on, so a stolen or compromised member can't enlist a computer that hasn't agreed.
- **The person chooses which models the helper offers,** from the models already downloaded on it. A helper never downloads a model because another computer asked for one.
- **Limits, set on the helper,** with these defaults:
  - **plugged in only** (on by default; a computer without a battery is always plugged in);
  - **stop on battery:** when the power cable comes out, the helper ends the running call with the reason (§6);
  - **quiet hours:** no shared work in the quiet hours set for background jobs, unless the person allows it. This extends ADR-0032 §1, where quiet hours stop tier 3 only;
  - **pause all** (ADR-0013 §2) stops shared work of every tier, which also extends ADR-0032 §1;
  - **only while idle:** no shared work while someone uses this computer (input in the last 5 minutes). On by default on laptops, off on desktops and servers. Where the operating system doesn't report idle time to a program without `unsafe` code (ADR-0009), the setting isn't offered and Settings says why;
  - **a memory cap:** at most a set share of the computer's memory (default half) and of its GPU memory (default half), checked with the fit estimator before a model is loaded for a requester (ADR-0032 §4);
  - **a compute cap:** one shared call at a time, and on CPU-only computers at most a set number of threads.
- **The helper's own person comes first, always.** Work from another computer runs below the helper's own tier-1 work, whatever tier order the person set (ADR-0032 O1). Unlike other running work (ADR-0032 §3), a running remote call **is stopped** when tier-1 work starts on the helper, and ends with the reason "Someone is using the studio desktop" (§6).
- **A requester can keep its own requests at home:** "Keep this computer's requests on it", a device-scoped setting on the requester (for example on a work laptop). With it on, nothing that starts on this computer goes to a helper.

### 4. Choosing where a chat turn runs

- **Whole requests, one computer each.** A request runs on one computer that holds the whole model file. A model is never split across computers (§9).
- **Exactly the model file asked for.** A helper qualifies only if it offers the same model file (§1). A request never moves to a different model, quantisation or provider without the person choosing it (ADR-0014 §5, no silent fallback). The hash is what the helper reports; a compromised helper could serve another model under it (threat model).
- **Chats only, in phase 1.** A chat whose model is a local model may run on a helper. Jobs and add-on slots keep ADR-0014 §5 unchanged: they run where they name, and a named model that isn't available fails clearly. Phase 2 may let them opt in (§12).
- **Candidates:** the requester itself, and each helper that is reachable on a direct route (§5), offers the model file, and said in its last notice that it can take work.
- **Order: the shortest estimated time to finish,** from each candidate's own estimate: its wait, any model load, and its measured speed for this model (ADR-0032 §7). **A tie goes to the requester**, so nothing leaves the computer without a reason.
- **The capacity notice.** Each helper sends its peers a notice on the paired channel, directly (never passed on), at most once every 10 seconds, combining changes in between. It holds:
  - a sequence number, the time it was sent, and the sender's chain head;
  - for each model file it offers: its id and hash, whether it is loaded, the estimated wait before a new call would start, and the measured tokens per second;
  - one flag, **can take work now**, and no reason for it. The reason (battery, idle, quiet hours) would tell every member, live, when the person is at each computer.

  A requester ignores a notice older than 30 seconds, or with a sequence number not above the last one it saw from that helper.
- **The person can pin a chat** to one computer in the chat's model menu ("Run on: this computer", or a named computer). The pin names the computer's device id, so it means the same computer wherever the chat is opened. A pinned chat never moves; if that computer isn't available, the chat says so.

### 5. What a helper sees, and how the work travels

- **Only the model call moves.** The agent loop, tools, memory, files and approvals stay on the requester (ADR-0020). The call carries:
  - the **prompt already rendered** by the requester with the chat template and settings it uses for that model (`docs/models/tuning-log.md`), so the helper can't change how the prompt is put together;
  - the sampling settings, stop strings, the context length, and a cap on tokens and time (threat model).

  In v1 a call carries no grammar or JSON-schema constraint; a request that needs one stays on the requester. The helper returns the model's tokens and nothing else. It calls no tools and reads nothing of the requester's.
- **The helper doesn't save prompts or answers.** It writes neither to disk. Its logs and its Activity panel record metadata only: which computer asked, which model, how long, how many tokens (ADR-0032 §8). Saved model states (the KV cache, which lets a later turn skip work already done) are keyed by the requesting computer and dropped when the call ends; v1 keeps nothing between calls. Like any program, parts of the prompt may reach the operating system's swap or sleep file. Full-disk encryption (FileVault, BitLocker, LUKS) protects those, and Settings says so.
- **Direct routes only.** The call travels over the paired channel: TLS 1.3 with both sides' pinned keys (ADR-0014 §2), on the same local network or on a path the person opened (a VPN or overlay, ADR-0014 §4a default 3). **It never goes through the Relay**, as ADR-0014 §4a already decides for the desktop's model used by the Node. The Relay stores messages and passes them on later, which is too slow for streaming an answer. Keeping the calls off it also keeps their size and timing off it.
- **How helpers listen, and how requesters find them** (amends ADR-0014 §4a, where only the Node listens):
  - a helper listens **only while sharing is on**, on local-network addresses only, under the same rules as the Node: private ranges, no UPnP or NAT-PMP, and the paired channel with pinned keys;
  - it is **not announced by mDNS**: on a café or office network that would tell everyone an Almend computer is there;
  - its addresses travel **inside the group** as a small record signed by the helper's device key, delivered by the Node to the other members (sealed, ADR-0014 §3). A requester tries those addresses and uses the first that answers with the helper's pinned key;
  - a path the person opened for a helper is a setting on that helper, with the same warnings as ADR-0014 §4a default 3.
- **Trust, stated plainly:** a helper is as trusted as any computer of the group. Someone who controls a helper, its operating system or its memory can read what it serves while it serves it, and can return a wrong answer. Settings › Devices says so where a helper is turned on: "Your other computers can send this one their prompts. It doesn't save them."

### 6. When a helper goes away mid-answer

A laptop lid closes, a desktop sleeps, Wi-Fi drops.

- **The helper says why when it can.** It ends the call with a reason before it stops: on battery, going to sleep (from the operating system's sleep notice), someone is using it, paused, or its limits changed.
- **Silence counts too.** The helper sends a heartbeat every 2 seconds for each call it holds, while queued, while loading a model and while answering. With no token or heartbeat for 5 seconds, the requester treats the call as ended.
- **A helper that is slow to start** is treated the same: a call that hasn't produced its first token by the helper's own estimate plus half again plus 10 seconds is cancelled.
- **Before the first visible token:** the requester runs the request on the next candidate (§4), or on itself if it qualifies. The answer shows "Moved to this computer: the studio desktop went to sleep". This is visible, never silent. Hidden reasoning tokens don't count as visible.
- **After visible tokens:** the answer stops where it is, marked "The studio desktop went to sleep". It offers **Continue on this computer**, or on another qualifying computer. Continue sends the same request with the visible part of the answer, so the same model carries on from there, and the mark names both computers ("on the studio desktop, finished on this computer"). If the answer stopped inside hidden reasoning or a tool call, or the model's chat template can't continue an answer, Continue starts that answer again instead and says so. If no other computer has the model file, it says so and offers **Try again later**.
- **A tool call the model asked for** is run by the requester as usual (§5), so a helper going away never leaves a tool call half done.
- **A helper that comes back** never sends the rest of an answer the requester has given up on: each call has an id, and the requester refuses tokens for a finished one.

### 7. Incognito chats never leave the computer

- **An incognito chat never leaves the computer it is on.** It is pinned there, with no setting to change that. If its model isn't available there, the chat says so, as today.
- **This is a new rule.** Today an incognito chat's model and tools still receive what the person sends, as in any chat, and that model may be a cloud provider (`docs/user/chats.md`). But incognito chats aren't synced, so a helper doesn't already hold them, and the reason in §2 doesn't apply to them.

### 8. How it shows

- **Each answer says where it ran,** in the place where the app already says whether a model ran on the computer or in the cloud: "Gemma 4 12B · on the studio desktop". The host draws this mark; an add-on can't imitate it (ADR-0013 §10.2).
- **Settings › Devices** gains:
  - on the This computer card, the switch, models and limits of §3, the trust sentence of §5, and "Keep this computer's requests on it";
  - on each row of Paired devices, whether that computer is helping now and the models it offers.
- **The Activity panel** (ADR-0032 §8) shows work served for other computers, by computer and model, with no content.
- **Before code,** the screens go to the Design System for review, with the approved wording.

### 9. One whole model per computer, not one model split across computers

- **Chosen: whole requests on one computer.** Each answer depends on one computer staying awake. It needs no protocol beyond the paired channel, and the model runs as fast as that computer allows.
- **Not chosen: splitting one model across computers.** There are two ways to split: by layers, where each computer runs some of the model's layers in turn (pipeline parallel), or by splitting each layer's work (tensor parallel). Splitting lets a group run a model too large for any one of its computers. But every token waits on network round trips between the parts, so over home Wi-Fi or Ethernet it is rarely faster than one computer that holds the whole model, and usually slower. It fails when any one part sleeps, and the existing tools for it trust the network (§10). It is left for later, for wired computers only, if people ask for models that no single computer of theirs can hold.

### 10. Reusing open source

We looked at the current open-source projects for sharing inference between machines, as of 2026-12-27. This was read only: nothing was installed or run.

| Project | Licence | What it does | Security | Fit |
|---|---|---|---|---|
| [llama.cpp RPC](https://github.com/ggml-org/llama.cpp/blob/master/tools/rpc/README.md) | MIT | Splits one model's layers across machines; each worker offers its GPU or CPU over its own TCP protocol | No authentication or encryption. Its README calls it a proof of concept, not for open or sensitive networks. Advisories have let a peer read or write the worker's memory (for example [CVE-2024-42478 and CVE-2024-42479](https://github.com/ggml-org/llama.cpp/security/advisories)), which can lead to running code on it | Our own engine, but a peer that reaches a worker can take it over. Not for v1 (§9) |
| [exo](https://github.com/exo-explore/exo) | Apache-2.0 | Splits one model across Apple computers with MLX; machines find each other on the network | No authentication between machines is documented | No GGUF or llama.cpp; Python |
| [Petals](https://github.com/bigscience-workshop/petals) | MIT | Splits a model across a public or private swarm | Its README says data is processed by other people in the public swarm | Python; [last release 2023](https://github.com/bigscience-workshop/petals/releases) |
| [distributed-llama](https://github.com/b4rtaz/distributed-llama) | MIT | Tensor parallel across 2, 4, 8 … machines | Plain TCP; no authentication is mentioned | Its own model format |
| [vLLM](https://docs.vllm.ai/en/latest/serving/parallelism_scaling.html) with Ray | Apache-2.0 | Tensor and pipeline parallel across servers | Its docs say traffic between nodes is unencrypted | Data-centre GPUs; Python |
| [LocalAI](https://localai.io/docs/administration/p2p-migration/) | MIT | Routes whole requests to machines that serve a model, and uses llama.cpp RPC for splitting. Since its November 2026 redesign, machines join by a one-time invite with a phrase to compare, and are revoked one by one | Peers see the requests they serve; RPC workers keep RPC's risk | A whole server, not a library. Its join-and-revoke design is the one we already have (ADR-0014 §2) |
| [llama-swap](https://github.com/mostlygeek/llama-swap) | MIT | Swaps models on one machine, and can pass requests for some models on to other machines (`peers`) | TLS and API keys | A separate process; the idea of advertising which models a machine serves |
| [Paddler](https://github.com/intentee/paddler) | Apache-2.0 | A balancer that sends whole requests to agents running llama.cpp, by free slots | No authentication shown; assumes a trusted network | Rust and llama.cpp, the closest in shape; the idea of choosing by free slots |
| Ollama | MIT | One machine; no scheduling across machines | — | — |

- **Conclusion:** no project gives whole-request routing with our pairing, pinned keys and per-device consent, and every project that splits a model trusts the network. We build routing in Rust on the paired channel and `dn-queue`, and borrow ideas only: advertising served models (llama-swap) and choosing by free capacity (Paddler). No new dependency.
- **If splitting is ever wanted** (§9), llama.cpp RPC is the only candidate that runs our model files, and only on these terms:
  - on wired connections between the person's own computers;
  - carried inside the paired channel, never on a listening port of its own;
  - on a current llama.cpp build;
  - behind its own labelled setting.

  Even then, a computer that drives a worker must be treated as able to take it over.

### 11. Licence

- **Shared load is part of Mesh** (ADR-0042 §3), with the Node and sync (ADR-0014 §9a, ADR-0025 §9). It uses the same signed, offline licence check. A single computer needs no licence, as today.
- **Where the code lives** (ADR-0042 §2):
  - the message types (capacity notice, call, tokens, heartbeat, end) and the address record go in free crates, as types no key gates;
  - choosing a helper (on the requester) and serving calls (on the helper) go in `commercial/`, each behind the licence key. Serving is a server route in ADR-0042 §2's sense, so it checks too.
- **Both sides check.** A requester without a valid licence sends no calls. A helper without one stops offering models, ends its running call with the reason, and stops listening.
- **When the licence lapses,** shared load stops and every computer answers only its own requests. Nothing is deleted.

### 12. Phases

1. **Chat turns** between the computers of one group, on direct routes: capacity notices, the address record, choosing, the answer mark, and §6.
2. **Background work, phones and paired apps,** in its own ADR. Add-on jobs and long-job segments may opt in to run on an idle helper (tiers 3 and 4); that ADR says who is asked before a long job starts (ADR-0032 O2). Requests that arrive from a phone or a paired app may go to a helper; that ADR amends ADR-0030 §2 and §3, and says which models an app is offered and what its estimates include.
3. **Team helpers,** in a separate ADR: a computer that a team designates, such as an office desktop or a server, serves members of a shared space, with its own consent, limits and trust wording (O2).

## Threat model

| Threat | Defence |
|---|---|
| A helper reads the prompts it serves | It is a computer of the group and already holds the group key and the synced chats (§2). Incognito never leaves (§7). Phones and paired apps are out of phase 1 (§12). |
| A compromised member enlists computers that haven't agreed | Consent is device-scoped, set on the helper itself, and never syncs (§3). |
| A removed or stolen computer keeps serving, or keeps asking | Each notice and call carries the chain head; a peer whose head is behind is refused, and a requester fetches the newest chain before its first call (§2). |
| A helper serves another model under the claimed hash, or returns wrong or harmful text | Same trust as any computer of the group. Tools still need the requester's approvals (§5). The answer mark names the computer (§8). |
| A compromised member attacks a helper's inference engine with a crafted call | Every field is checked and bounded before it reaches llama.cpp: the prompt's size, the context length, the token and time caps, and the sampling values. No grammar strings in v1 (§5). |
| A compromised member keeps the helper busy, or makes it swap models over and over | One call at a time; per requesting computer, at most 30 calls a minute, 4,096 tokens and 10 minutes per call, and one model load per 10 minutes. Local tier-1 work stops a remote call (§3). |
| The capacity notice tells members when the person is at each computer | One "can take work now" flag, with no reason (§4). |
| An old notice is replayed | Sequence number and time; older or repeated ones are ignored (§4). |
| A helper lies about its capacity | It wastes only the requester's time: a call is cancelled once it is late against the helper's own estimate (§6), and a requester skips a helper that failed twice in 10 minutes for the next 10 minutes. |
| A new listening port on laptops | Only while sharing is on, local addresses only, pinned keys, no mDNS announcement (§5). |
| An eavesdropper on the network | TLS 1.3 with pinned keys on direct routes; nothing goes through the Relay (§5). |
| Prompts reach the helper's disk | The helper saves none; swap and sleep files are covered by full-disk encryption, which Settings recommends (§5). |
| A helper's late tokens are mixed into another answer | Each call has an id; tokens for a finished call are refused (§6). |
| One side's licence has lapsed | Both sides check; the side without a licence takes no part (§11). |

## Options considered

| Option | Why not chosen |
|---|---|
| **Whole requests on one computer of the device group, over the paired channel (chosen)** | |
| Split one model across computers (llama.cpp RPC, exo, Petals) | Rarely faster than one computer that holds the model; fails if any part sleeps; the tools trust the network (§9, §10) |
| Every call through the Node | One more hop, and nothing works while the Node is asleep, though two other computers are awake |
| A central server that dispatches work | Against ADR-0014 §4: nothing needs an Almend server |
| Through the Relay when not on the same network | Too slow for streaming (ADR-0014 §4a); puts the size and timing of every model call on the Relay |
| Helpers announced by mDNS | Tells every network the computer joins that an Almend computer is there |
| Helpers on by default | A computer would take work its person never agreed to; on a laptop, battery and heat |
| Let colleagues' computers help now | A different trust decision (§2); left to its own ADR |

## Trade-offs

- **Running a big model needs one computer that holds it.** A group of small laptops gets no larger model from this design.
- **One wake-up dependency per answer:** if the helper sleeps, the answer stops and the person continues elsewhere (§6). Moving by itself is only safe before the first visible token.
- **No reuse of saved model states on helpers** in v1, so a long chat's later turns are slower to start on a helper than on the requester.
- **The direct-route rule** means a laptop away from home gets no help from the desktop at home, unless the person opened a path (§5).
- **A new listener** on computers that aren't the Node, while sharing is on.

## Consequences

- `dn-queue` (ADR-0032) gains remote candidates and remote work: it keeps capacity notices, ranks candidates by estimated time to finish (§4), and on a helper keeps remote calls below local tier 1 and stops them when tier-1 work starts (§3).
- The paired channel gains, as a protocol minor version: the capacity notice, the address record, a call with an id and cancel, streamed tokens, heartbeats, and the end of a call with a reason.
- `dn-inference` runs a call for another computer from a rendered prompt, with bounded settings, without saving its state.
- A desktop that isn't the Node listens on local addresses while sharing is on.
- `dn node share` on a headless Node.
- Settings › Devices, the Activity panel, the chat's model menu and the answer mark change (§8), after Design System review.

## Questions for the owner

- **O1. Default:** should helpers stay off until turned on on each computer (recommended), or should a plugged-in desktop offer its models by default once Mesh is active?
- **O2. Team helpers:** design them now as phase 3 in a separate ADR, or wait until people ask?
- **O3. Continue after a helper stops:** offer Continue (recommended), or only Try again from the start?
- **O4. Licence:** keep shared load in Mesh (recommended), or in Team only?

## Action items

1. Owner decisions O1 to O4.
2. Design System: the screens of §8.
3. Phase 1: the address record and the helper's listener; capacity notices and the call on the paired channel; remote candidates in `dn-queue`; the answer mark; §6.
4. Phase 2, in its own ADR: background work, phones and paired apps (amends ADR-0030).
5. Phase 3 (if O2): a separate ADR for team helpers.

//! One thread per loaded model. It owns the model's chat context for as long as the model is
//! loaded, so a call can reuse what the last calls left in the KV cache ([`super::slots`]).
//!
//! - **Jobs run one at a time,** in the order they arrive. The backend's semaphore still
//!   decides who may send one, so `Busy` works as before.
//! - **The context is made on the first job** and kept until the model is unloaded. Unloading
//!   drops the job sender, which ends the thread.
//! - **With prompt reuse off,** every call clears the cache first, so the work is what it was
//!   with a fresh context per call.
//! - **A LoRA adapter (#589) is set on the context between requests,** when a request names
//!   another one than the last. What the cache holds was computed with the old one, so the
//!   live sequence is saved under it and cleared ([`slots::Adapter`]).
//! - **An error or panic during a job** drops the context and every saved sequence, since
//!   their contents are no longer known. The next job starts clean.

use super::draft;
use super::slots::{self, SlotCache, Source};
use super::{BenchRun, Loaded, context, piece, request_tokens, sampler, send, utf8::Utf8Buf};
use crate::harmony::{HarmonyParser, Piece};
use crate::mistral_calls::MistralCalls;
use crate::muse_messages::MuseMessages;
use crate::stream::Item;
use crate::tags::TagParser;
use crate::{InferenceError, Result};
use dn_core::chat::{ChatRequest, FinishReason, StreamEvent, Usage};
use dn_providers::Effort;
use llama_cpp_2::LlamaStateSeqFlags;
use llama_cpp_2::SeqState;
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};

pub(super) enum Job {
    Chat {
        req: Box<ChatRequest>,
        effort: Effort,
        tx: mpsc::Sender<Item>,
        permit: OwnedSemaphorePermit,
    },
    Bench {
        n_prompt: u32,
        n_gen: u32,
        reply: oneshot::Sender<Result<BenchRun>>,
        permit: OwnedSemaphorePermit,
    },
    Stats {
        reply: oneshot::Sender<CacheStats>,
    },
}

/// What the prompt cache holds now, for `dn run -v` and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct CacheStats {
    /// Tokens in the live sequence.
    pub live_tokens: usize,
    /// Sequences saved in RAM.
    pub saved: usize,
    /// Their size in bytes.
    pub saved_bytes: usize,
}

/// Starts the worker for `l`. It runs until every sender is dropped.
pub(super) fn spawn(
    l: Arc<Loaded>,
) -> Result<(std::sync::mpsc::Sender<Job>, std::thread::JoinHandle<()>)> {
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::Builder::new()
        .name("dn-llamacpp-model".into())
        .spawn(move || {
            let mut w = Worker::new(&l);
            while let Ok(job) = rx.recv() {
                w.run(job);
            }
        })
        .map_err(|e| InferenceError::Runtime(e.to_string()))?;
    Ok((tx, thread))
}

/// What the live sequence holds (`seq 0`).
struct Live<'m> {
    ctx: LlamaContext<'m>,
    /// The tokens at positions `0..tokens.len()`, exactly as decoded.
    tokens: Vec<LlamaToken>,
    /// The adapter set on `ctx`, which `tokens` were computed with.
    adapter: slots::Adapter,
}

struct Worker<'m> {
    l: &'m Loaded,
    live: Option<Live<'m>>,
    /// The draft model's context, when the model has one. It follows the live sequence.
    draft: Option<Live<'m>>,
    cache: SlotCache<LlamaToken, SeqState>,
}

impl<'m> Worker<'m> {
    fn new(l: &'m Loaded) -> Self {
        Self {
            l,
            live: None,
            draft: None,
            cache: SlotCache::new(usize::try_from(l.opts.prompt_cache.ram_bytes).unwrap_or(0)),
        }
    }

    fn run(&mut self, job: Job) {
        match job {
            Job::Chat {
                req,
                effort,
                tx,
                permit,
            } => {
                let _active = super::ActiveGuard::new();
                let _permit = permit;
                let r = self.guarded(|w| w.chat(&req, effort, &tx));
                if let Err(e) = r {
                    let _ = tx.blocking_send(Err(e.into()));
                }
            }
            Job::Bench {
                n_prompt,
                n_gen,
                reply,
                permit,
            } => {
                let _permit = permit;
                let r = self.guarded(|w| w.bench(n_prompt, n_gen));
                let _ = reply.send(r);
            }
            Job::Stats { reply } => {
                let _ = reply.send(CacheStats {
                    live_tokens: self.live.as_ref().map_or(0, |l| l.tokens.len()),
                    saved: self.cache.len(),
                    saved_bytes: self.cache.bytes(),
                });
            }
        }
    }

    /// Runs `f`, turning a panic into an error. After any error the cache state is unknown,
    /// so the context and the saved sequences go.
    fn guarded<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        let r = match r {
            Ok(r) => r,
            Err(p) => Err(InferenceError::Runtime(format!(
                "generation panicked: {}",
                super::panic_message(p.as_ref())
            ))),
        };
        if r.is_err() {
            self.live = None;
            self.draft = None;
            self.cache.clear();
        }
        r
    }

    fn live(&mut self) -> Result<&mut Live<'m>> {
        if self.live.is_none() {
            self.live = Some(Live {
                ctx: context(self.l, false)?,
                tokens: Vec::new(),
                adapter: None,
            });
        }
        Ok(self.live.as_mut().expect("just made"))
    }

    /// Sets `want` on the live context if another adapter is set. The live sequence was
    /// computed with the old one, so it's saved under it (when it's worth it) and cleared.
    fn set_adapter(&mut self, want: &slots::Adapter) -> Result<()> {
        let enabled = self.l.opts.prompt_cache.enabled && self.l.prefix_reuse.is_ok();
        let cap = self.cache.cap();
        let l = self.l;
        let live = self.live()?;
        if live.adapter == *want {
            return Ok(());
        }
        let old = std::mem::take(&mut live.tokens);
        let size = live
            .ctx
            .state_seq_get_size_ext(0, LlamaStateSeqFlags::empty());
        let stash = if enabled && slots::worth_saving(old.len(), 0) && size <= cap {
            let state = live
                .ctx
                .state_seq_get(0, LlamaStateSeqFlags::empty())
                .map_err(|e| InferenceError::Runtime(format!("save cached prompt: {e}")))?;
            Some(slots::Saved {
                tokens: old,
                adapter: live.adapter.clone(),
                state,
            })
        } else {
            None
        };
        live.ctx.clear_kv_cache();
        let lock = |id: &str| {
            l.adapters
                .get(id)
                .ok_or_else(|| {
                    InferenceError::Adapter(format!("{id} wasn't loaded with this model"))
                })?
                .lock()
                .map_err(|_| InferenceError::Runtime("adapter lock poisoned".into()))
        };
        match (want, &live.adapter) {
            (Some((id, bits)), _) => live
                .ctx
                .lora_adapter_set(&mut *lock(id)?, f32::from_bits(*bits))
                .map_err(|e| InferenceError::Adapter(format!("set {id}: {e}")))?,
            // Clearing takes an adapter but clears every one.
            (None, Some((id, _))) => live
                .ctx
                .lora_adapter_remove(&mut *lock(id)?)
                .map_err(|e| InferenceError::Adapter(format!("clear {id}: {e}")))?,
            (None, None) => {}
        }
        live.adapter = want.clone();
        if let Some(s) = stash {
            self.cache.put(s);
        }
        Ok(())
    }

    /// Prepares the live sequence for `prompt` with `adapter` and returns how many of its
    /// tokens are already in the cache (0 with reuse off, or when the model can't keep a
    /// prefix).
    fn reuse(&mut self, prompt: &[LlamaToken], adapter: &slots::Adapter) -> Result<usize> {
        self.set_adapter(adapter)?;
        let enabled = self.l.opts.prompt_cache.enabled && self.l.prefix_reuse.is_ok();
        let cap = self.cache.cap();
        let l = self.l;
        if !enabled {
            let live = self.live()?;
            live.ctx.clear_kv_cache();
            live.tokens.clear();
            return Ok(0);
        }
        let source = {
            let live_tokens = self.live.as_ref().map_or(&[][..], |l| &l.tokens[..]);
            slots::choose(live_tokens, prompt, adapter, &self.cache)
        };
        let keep = match source {
            Source::Live { keep } => keep,
            Source::Saved { index, keep } => {
                let saved = self.cache.take(index);
                let live = self.live()?;
                let old = std::mem::take(&mut live.tokens);
                let size = live
                    .ctx
                    .state_seq_get_size_ext(0, LlamaStateSeqFlags::empty());
                let stash = if old.len() >= slots::MIN_SAVE && size <= cap {
                    Some(live.ctx.state_seq_get(0, LlamaStateSeqFlags::empty()))
                } else {
                    None
                };
                live.ctx
                    .state_seq_set(&saved.state, 0)
                    .map_err(|e| InferenceError::Runtime(format!("restore cached prompt: {e}")))?;
                live.tokens = saved.tokens;
                if let Some(state) = stash {
                    let state = state
                        .map_err(|e| InferenceError::Runtime(format!("save cached prompt: {e}")))?;
                    self.cache.put(slots::Saved {
                        tokens: old,
                        adapter: adapter.clone(),
                        state,
                    });
                }
                keep
            }
        };
        let live = self.live()?;
        let mut keep = slots::keep_for(keep, prompt.len());
        if keep > 0 && !slots::swa_allows(keep, live.ctx.kv_cache_seq_pos_min(0), l.swa_window) {
            keep = 0;
        }
        // The rest of the live sequence goes. Before it does, save it if a real part of it
        // goes (another chat, not just the re-rendered end of this one's last answer), so the
        // chat it belongs to can come back to it.
        let size = live
            .ctx
            .state_seq_get_size_ext(0, LlamaStateSeqFlags::empty());
        if slots::worth_saving(live.tokens.len(), keep) && size <= cap {
            let state = live
                .ctx
                .state_seq_get(0, LlamaStateSeqFlags::empty())
                .map_err(|e| InferenceError::Runtime(format!("save cached prompt: {e}")))?;
            let tokens = live.tokens.clone();
            self.cache.put(slots::Saved {
                tokens,
                adapter: adapter.clone(),
                state,
            });
        }
        let live = self.live()?;
        if keep == 0 {
            live.ctx.clear_kv_cache();
        } else if live
            .ctx
            .kv_cache_seq_rm(0, Some(keep as u32), None)
            .is_err()
        {
            live.ctx.clear_kv_cache();
            keep = 0;
        }
        live.tokens.truncate(keep);
        Ok(keep)
    }

    fn chat(&mut self, req: &ChatRequest, effort: Effort, tx: &mpsc::Sender<Item>) -> Result<()> {
        let l = self.l;
        let (tokens, in_think) = request_tokens(l, req, effort)?;
        let vocab = l.model.vocab();
        let n_prompt = tokens.len();
        if n_prompt as u32 >= l.n_ctx {
            return Err(InferenceError::ContextOverflow {
                prompt: n_prompt,
                n_ctx: l.n_ctx,
            });
        }
        let max_new = turn_limit(req, l.n_ctx, n_prompt);

        let cached = self.reuse(&tokens, &slots::adapter_key(req.adapter.as_ref()))?;
        let live = self.live()?;
        let n_batch = l.opts.n_batch.max(1) as usize;
        let mut batch = LlamaBatch::new(n_batch, 1);
        let read_start = Instant::now();
        if !decode_from(live, &tokens, cached, n_batch, &mut batch, &|| {
            tx.is_closed()
        })? {
            return Ok(());
        }
        // decode() may return before the GPU finishes; wait so the timing is real.
        live.ctx.synchronize();
        let prompt_ms = read_start.elapsed().as_millis() as u32;
        let write_start = Instant::now();

        let mut sampler = sampler(l, req, effort)?;
        let mut out = Emitter {
            tx,
            vocab: &vocab,
            markers: &l.harmony_markers,
            parser: if l.harmony {
                Reader::Harmony(HarmonyParser::new().with_tools(!req.tools.is_empty()))
            } else {
                Reader::Tags(
                    TagParser::new()
                        .in_think(in_think)
                        .with_tools(!req.tools.is_empty()),
                )
            },
            mistral: l
                .mistral_calls
                .map(|(calls, args)| (calls, args, MistralCalls::default())),
            muse: l.muse.map(|ids| (ids, MuseMessages::new())),
            utf8: Utf8Buf::default(),
            generated: 0,
            reasoning: 0,
            max_new,
        };
        let mut usage = Usage {
            input_tokens: n_prompt as u32,
            cached_input_tokens: cached as u32,
            prompt_ms,
            ..Usage::default()
        };
        let finish = match l.draft.as_ref() {
            None => {
                let live = self.live.as_mut().expect("made by reuse");
                plain(live, &mut sampler, &mut out, &mut batch)?
            }
            Some(d) => {
                if self.draft.is_none() {
                    self.draft = Some(Live {
                        ctx: super::draft_context(l, d)?,
                        tokens: Vec::new(),
                        adapter: None,
                    });
                }
                let (Some(live), Some(draft)) = (self.live.as_mut(), self.draft.as_mut()) else {
                    unreachable!("both made above");
                };
                let mut s = Speculation {
                    l,
                    live,
                    draft,
                    max_k: d.max_tokens,
                    n_batch,
                };
                s.run(&mut sampler, &mut out, &mut usage, &mut batch)?
            }
        };
        // None: the stream was dropped.
        let Some(mut finish) = finish else {
            return Ok(());
        };
        if !out.finish() {
            return Ok(());
        }
        // A tool call that couldn't run is not the answer. If the model can write it again, the
        // step says so and ends as usual (the agent loop decides how many tries it gets);
        // otherwise the turn fails, with the reason.
        if let Some(why) = out.parser.refused() {
            match out.parser.refusal() {
                Some(ev) => {
                    if !send(tx, ev) {
                        return Ok(());
                    }
                }
                None => return Err(InferenceError::Runtime(why.into())),
            }
        }
        if out.parser.tool_calls() > 0 {
            finish = FinishReason::ToolCalls;
        }
        usage.output_tokens = out.generated as u32;
        usage.reasoning_tokens = out.reasoning as u32;
        usage.gen_ms = write_start.elapsed().as_millis() as u32;
        send(
            tx,
            StreamEvent::Done {
                finish_reason: finish,
                usage,
            },
        );
        Ok(())
    }

    /// llama-bench style: a cold prompt of exactly `n_prompt` tokens, then `n_gen` greedy
    /// tokens. The live sequence is cleared first and left empty.
    fn bench(&mut self, n_prompt: u32, n_gen: u32) -> Result<BenchRun> {
        let l = self.l;
        if n_prompt + n_gen >= l.n_ctx {
            return Err(InferenceError::ContextOverflow {
                prompt: (n_prompt + n_gen) as usize,
                n_ctx: l.n_ctx,
            });
        }
        let vocab = l.model.vocab();
        let seed_text = "The quick brown fox jumps over the lazy dog. ".repeat(64);
        let base = vocab.tokenize(seed_text.as_bytes(), false, false);
        let tokens: Vec<LlamaToken> = base
            .iter()
            .cycle()
            .take(n_prompt as usize)
            .copied()
            .collect();
        self.set_adapter(&None)?;
        let live = self.live()?;
        live.ctx.clear_kv_cache();
        live.tokens.clear();
        let n_batch = l.opts.n_batch.max(1) as usize;
        let mut batch = LlamaBatch::new(n_batch, 1);

        let t0 = Instant::now();
        decode_from(live, &tokens, 0, n_batch, &mut batch, &|| false)?;
        // decode() may return before the GPU finishes; wait so the timing is real.
        live.ctx.synchronize();
        let prompt_ms = t0.elapsed().as_secs_f64() * 1e3;

        let mut sampler = LlamaSampler::greedy();
        let t1 = Instant::now();
        for _ in 0..n_gen {
            let token = sampler.sample(&live.ctx, batch.n_tokens() - 1);
            decode_one(live, token, &mut batch)?;
        }
        live.ctx.synchronize();
        let gen_ms = t1.elapsed().as_secs_f64() * 1e3;
        live.ctx.clear_kv_cache();
        live.tokens.clear();
        let rate = |n: u32, ms: f64| if ms > 0.0 { n as f64 * 1e3 / ms } else { 0.0 };
        Ok(BenchRun {
            n_prompt,
            n_gen,
            prompt_ms,
            gen_ms,
            prompt_tokens_per_s: rate(n_prompt, prompt_ms),
            gen_tokens_per_s: rate(n_gen, gen_ms),
        })
    }
}

/// Decodes `tokens[from..]` at their positions, in `n_batch` chunks, with logits only for the
/// last token. Returns `false` if `cancelled` turned true between chunks; the live sequence
/// then holds what was decoded so far.
fn decode_from(
    live: &mut Live<'_>,
    tokens: &[LlamaToken],
    from: usize,
    n_batch: usize,
    batch: &mut LlamaBatch<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<bool> {
    debug_assert_eq!(live.tokens.len(), from);
    let last = tokens.len().saturating_sub(1);
    for chunk in tokens[from..].chunks(n_batch) {
        if cancelled() {
            return Ok(false);
        }
        batch.clear();
        for &t in chunk {
            let i = live.tokens.len() + batch.n_tokens() as usize;
            batch
                .add(t, i as i32, &[0], i == last)
                .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        }
        live.ctx
            .decode(batch)
            .map_err(|e| InferenceError::Runtime(format!("decode: {e}")))?;
        live.tokens.extend_from_slice(chunk);
    }
    Ok(true)
}

/// Decodes one generated token after the live sequence.
fn decode_one(live: &mut Live<'_>, token: LlamaToken, batch: &mut LlamaBatch<'_>) -> Result<()> {
    batch.clear();
    batch
        .add(token, live.tokens.len() as i32, &[0], true)
        .map_err(|e| InferenceError::Runtime(e.to_string()))?;
    live.ctx
        .decode(batch)
        .map_err(|e| InferenceError::Runtime(format!("decode: {e}")))?;
    live.tokens.push(token);
    Ok(())
}

/// What happens after a token is handed to the [`Emitter`].
enum Flow {
    Go,
    Stop(FinishReason),
    /// The stream was dropped.
    Closed,
}

/// The reader of a model's output: the `<think>` / `<tool_call>` tags, or harmony.
enum Reader {
    Tags(TagParser),
    Harmony(HarmonyParser),
}

impl Reader {
    /// Ordinary text. (Tags are read from it for the tag format; harmony never reads structure
    /// from text.)
    /// Whether the reader is inside the model's reasoning, by its own state.
    fn reasoning(&self) -> bool {
        match self {
            Self::Tags(t) => t.reasoning(),
            Self::Harmony(h) => h.reasoning(),
        }
    }

    fn text(&mut self, s: &str) -> Vec<StreamEvent> {
        match self {
            Self::Tags(t) => t.push(s),
            Self::Harmony(h) => h.feed(Piece::Text(s)),
        }
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        match self {
            Self::Tags(t) => t.finish(),
            Self::Harmony(h) => h.finish(),
        }
    }

    /// A tool call that did not run (see [`TagParser::refused`]); harmony reads none from text.
    fn refused(&self) -> Option<&'static str> {
        match self {
            Self::Tags(t) => t.refused(),
            Self::Harmony(_) => None,
        }
    }

    /// [`Self::refused`] as a reason the model can be told (see [`TagParser::refusal`]).
    fn refusal(&self) -> Option<StreamEvent> {
        match self {
            Self::Tags(t) => t.refusal(),
            Self::Harmony(_) => None,
        }
    }

    fn tool_calls(&self) -> u32 {
        match self {
            Self::Tags(t) => t.tool_calls(),
            Self::Harmony(h) => h.tool_calls(),
        }
    }
}

/// Turns sampled tokens into stream events, and knows when the answer is done.
struct Emitter<'a, 'v> {
    tx: &'a mpsc::Sender<Item>,
    vocab: &'a llama_cpp_2::vocab::LlamaVocab<'v>,
    /// The harmony markers' token ids (empty for other models).
    markers: &'a [(LlamaToken, &'static str)],
    parser: Reader,
    /// A Mistral 4 model's `[TOOL_CALLS]` and `[ARGS]` ids and the rewrite into `<tool_call>`.
    mistral: Option<(LlamaToken, LlamaToken, MistralCalls)>,
    /// A Muse model's four message-marker ids and the rewrite of its messages into `<think>`
    /// and `<tool_call>`.
    muse: Option<([LlamaToken; 4], MuseMessages)>,
    utf8: Utf8Buf,
    generated: usize,
    /// Of `generated`, the tokens written while the model was reasoning.
    reasoning: usize,
    max_new: usize,
}

/// The most tokens one turn may write, reasoning included. A request that names no limit
/// gets half the context window (at least [`MIN_DEFAULT_OUTPUT`]), not whatever is left of
/// it: a model that loops or over-thinks would otherwise run for minutes until the window is
/// full and then have nothing to show. Half, because reasoning and a whole-file artifact call
/// share the limit and a smaller share cuts honest turns short. Always within `room`.
pub(super) fn max_new_tokens(asked: Option<u32>, n_ctx: u32, room: usize) -> usize {
    let cap = asked.map_or_else(
        || (n_ctx as usize / 2).max(MIN_DEFAULT_OUTPUT),
        |m| m as usize,
    );
    cap.min(room)
}

/// What the request gets: its own limit or the default, within the window left after the
/// prompt.
pub(super) fn turn_limit(req: &ChatRequest, n_ctx: u32, n_prompt: usize) -> usize {
    max_new_tokens(
        req.max_tokens,
        n_ctx,
        (n_ctx as usize).saturating_sub(n_prompt),
    )
}

/// The least a default output limit allows, so a small window can still hold an answer.
const MIN_DEFAULT_OUTPUT: usize = 8192;

impl Emitter<'_, '_> {
    /// Before the first token.
    fn start(&self) -> Flow {
        if self.tx.is_closed() {
            Flow::Closed
        } else if self.max_new == 0 {
            Flow::Stop(FinishReason::Length)
        } else {
            Flow::Go
        }
    }

    /// Tokens that may still be written.
    fn left(&self) -> usize {
        self.max_new - self.generated
    }

    fn token(&mut self, token: LlamaToken) -> Flow {
        if self.tx.is_closed() {
            return Flow::Closed;
        }
        // A harmony model's `<|call|>` and `<|return|>` also end generation: the reader sees
        // them first. Only a control token is handed over as `Special`; what the model wrote
        // as text never is.
        let marker = self.markers.iter().find(|(t, _)| *t == token).map(|m| m.1);
        if let Reader::Harmony(h) = &mut self.parser
            && (marker.is_some() || self.vocab.is_control(token))
        {
            // Any other control token goes to the reader too, which ignores it: it is never
            // shown as text.
            let other =
                String::from_utf8(self.vocab.token_to_piece(token, true, None)).unwrap_or_default();
            for ev in h.feed(Piece::Special(marker.unwrap_or(&other))) {
                if !send(self.tx, ev) {
                    return Flow::Closed;
                }
            }
            if h.stopped() || self.vocab.is_eog(token) {
                return Flow::Stop(FinishReason::Stop);
            }
            self.generated += 1;
            self.reasoning += usize::from(self.parser.reasoning());
            return if self.generated >= self.max_new {
                Flow::Stop(FinishReason::Length)
            } else {
                Flow::Go
            };
        }
        if self.muse.is_some() {
            return self.muse_token(token);
        }
        if self.vocab.is_eog(token) {
            return Flow::Stop(FinishReason::Stop);
        }
        self.generated += 1;
        let text = match self.mistral.as_mut() {
            Some((calls, args, m)) => {
                let utf8 = &mut self.utf8;
                let vocab = self.vocab;
                m.token((&*calls, &*args), &token, || {
                    utf8.push(&piece(vocab, token))
                })
            }
            None => self.utf8.push(&piece(self.vocab, token)),
        };
        if let Some(s) = text {
            for ev in self.parser.text(&s) {
                if !send(self.tx, ev) {
                    return Flow::Closed;
                }
            }
            // A harmony model that began a turn that isn't the assistant's.
            if matches!(&self.parser, Reader::Harmony(h) if h.stopped()) {
                return Flow::Stop(FinishReason::Stop);
            }
            // A call that can't run: stop writing; the turn fails with the reason.
            if self.parser.refused().is_some() {
                return Flow::Stop(FinishReason::Stop);
            }
        }
        self.reasoning += usize::from(self.parser.reasoning());
        if self.generated >= self.max_new {
            Flow::Stop(FinishReason::Length)
        } else {
            Flow::Go
        }
    }

    /// One token of a Muse model: a message marker is structure (by id), anything else is text.
    /// `<|eot|>` ends the turn; `<|eom|>` only the message.
    fn muse_token(&mut self, token: LlamaToken) -> Flow {
        let Some((ids, m)) = self.muse.as_mut() else {
            return Flow::Go;
        };
        let is_marker = ids.contains(&token);
        if !is_marker && self.vocab.is_eog(token) {
            return Flow::Stop(FinishReason::Stop);
        }
        self.generated += 1;
        let (utf8, vocab) = (&mut self.utf8, self.vocab);
        let [a, b, c, d] = &*ids;
        let text = m.token([a, b, c, d], &token, || utf8.push(&piece(vocab, token)));
        let stopped = m.stopped();
        if let Some(s) = text {
            for ev in self.parser.text(&s) {
                if !send(self.tx, ev) {
                    return Flow::Closed;
                }
            }
            if self.parser.refused().is_some() {
                return Flow::Stop(FinishReason::Stop);
            }
        }
        if stopped || (is_marker && self.vocab.is_eog(token)) {
            return Flow::Stop(FinishReason::Stop);
        }
        self.reasoning += usize::from(self.parser.reasoning());
        if self.generated >= self.max_new {
            Flow::Stop(FinishReason::Length)
        } else {
            Flow::Go
        }
    }

    /// Sends what's left in the buffers. `false` if the stream was dropped.
    fn finish(&mut self) -> bool {
        let mut tail = self.utf8.finish();
        if let Some((_, m)) = self.muse.as_mut() {
            tail = m.text(&tail);
            tail.push_str(&m.finish());
        }
        if let Some((_, _, m)) = self.mistral.as_mut() {
            tail.push_str(&m.finish());
        }
        let mut evs = self.parser.text(&tail);
        evs.extend(self.parser.finish());
        evs.into_iter().all(|ev| send(self.tx, ev))
    }
}

/// `Some(finish)` to stop, `None` when the stream was dropped; `Go` goes on.
macro_rules! flow {
    ($f:expr) => {
        match $f {
            Flow::Go => {}
            Flow::Stop(f) => return Ok(Some(f)),
            Flow::Closed => return Ok(None),
        }
    };
}

/// What `LlamaSampler::sample` does, with the last step, accepting the token, made so a C++
/// exception from it is an error and not a crash: a grammar sampler that is told a token its
/// grammar can't take throws, and an exception that crosses into Rust aborts the process.
/// The sampler is not used again after an error: its grammar is in no state to go on from.
fn sample(sampler: &mut LlamaSampler, ctx: &LlamaContext<'_>, idx: i32) -> Result<LlamaToken> {
    let mut candidates = ctx.token_data_array_ith(idx);
    sampler.apply(&mut candidates);
    let token = candidates
        .selected_token()
        .ok_or_else(|| InferenceError::Runtime("the sampler picked no token".into()))?;
    sampler.try_accept(token).map_err(|e| {
        InferenceError::Runtime(format!(
            "the sampler could not take the token it picked (the tool-call grammar rejected it): {e}"
        ))
    })?;
    Ok(token)
}

/// One token at a time from the target model.
fn plain(
    live: &mut Live<'_>,
    sampler: &mut LlamaSampler,
    out: &mut Emitter<'_, '_>,
    batch: &mut LlamaBatch<'_>,
) -> Result<Option<FinishReason>> {
    flow!(out.start());
    loop {
        let token = sample(sampler, &live.ctx, batch.n_tokens() - 1)?;
        flow!(out.token(token));
        decode_one(live, token, batch)?;
    }
}

/// Cuts `live` back to its first `keep` tokens.
fn trim(live: &mut Live<'_>, keep: usize) -> Result<()> {
    if keep >= live.tokens.len() {
        return Ok(());
    }
    if keep == 0 {
        live.ctx.clear_kv_cache();
    } else {
        live.ctx
            .kv_cache_seq_rm(0, Some(keep as u32), None)
            .map_err(|e| InferenceError::Runtime(format!("cut the cache: {e}")))?;
    }
    live.tokens.truncate(keep);
    Ok(())
}

/// Speculative decoding ([`super::draft`]): the draft proposes, the target checks a whole
/// batch at once.
struct Speculation<'a, 'm> {
    l: &'m Loaded,
    live: &'a mut Live<'m>,
    draft: &'a mut Live<'m>,
    max_k: usize,
    n_batch: usize,
}

impl Speculation<'_, '_> {
    fn run(
        &mut self,
        sampler: &mut LlamaSampler,
        out: &mut Emitter<'_, '_>,
        usage: &mut Usage,
        batch: &mut LlamaBatch<'_>,
    ) -> Result<Option<FinishReason>> {
        flow!(out.start());
        // The draft keeps what it shares with the prompt (nothing with prompt reuse off); the
        // rest it decodes with the first step.
        let keep = if self.l.opts.prompt_cache.enabled {
            slots::common_prefix(&self.draft.tokens, &self.live.tokens)
        } else {
            0
        };
        trim(self.draft, keep)?;
        let mut dbatch = LlamaBatch::new(self.n_batch, 1);
        let mut greedy = LlamaSampler::greedy();
        let mut k = draft::START_K.min(self.max_k);
        let mut last = sample(sampler, &self.live.ctx, batch.n_tokens() - 1)?;
        flow!(out.token(last));
        loop {
            // Never draft past the context or the answer's limit.
            let room = (self.l.n_ctx as usize).saturating_sub(self.live.tokens.len() + 2);
            let k_now = k.min(room).min(out.left().saturating_sub(1));
            if k_now == 0 {
                decode_one(self.live, last, batch)?;
                last = sample(sampler, &self.live.ctx, 0)?;
                flow!(out.token(last));
                continue;
            }
            let drafted = self.propose(last, k_now, &mut dbatch, &mut greedy)?;
            // The target decodes `last` and every drafted token, with logits for each.
            batch.clear();
            let base = self.live.tokens.len();
            for (i, &t) in std::iter::once(&last).chain(&drafted).enumerate() {
                batch
                    .add(t, (base + i) as i32, &[0], true)
                    .map_err(|e| InferenceError::Runtime(e.to_string()))?;
            }
            self.live
                .ctx
                .decode(batch)
                .map_err(|e| InferenceError::Runtime(format!("decode: {e}")))?;
            let live = &*self.live;
            let v = draft::verify(&drafted, |i| sample(sampler, &live.ctx, i as i32))?;
            // Both caches keep `last` and the accepted tokens.
            self.live.tokens.push(last);
            self.live.tokens.extend_from_slice(&drafted[..v.accepted]);
            let n = self.live.tokens.len();
            self.live
                .ctx
                .kv_cache_seq_rm(0, Some(n as u32), None)
                .map_err(|e| InferenceError::Runtime(format!("cut the cache: {e}")))?;
            let keep = slots::common_prefix(&self.draft.tokens, &self.live.tokens);
            trim(self.draft, keep)?;
            usage.draft_tokens += drafted.len() as u32;
            usage.draft_accepted_tokens += v.accepted as u32;
            k = draft::next_k(k, drafted.len(), v.accepted, self.max_k);
            for &t in &drafted[..v.accepted] {
                flow!(out.token(t));
            }
            flow!(out.token(v.next));
            last = v.next;
        }
    }

    /// The draft catches up with the live sequence and `last`, then proposes `k` tokens
    /// greedily.
    fn propose(
        &mut self,
        last: LlamaToken,
        k: usize,
        dbatch: &mut LlamaBatch<'_>,
        greedy: &mut LlamaSampler,
    ) -> Result<Vec<LlamaToken>> {
        let from = self.draft.tokens.len();
        let mut seq = self.live.tokens.clone();
        seq.push(last);
        decode_from(self.draft, &seq, from, self.n_batch, dbatch, &|| false)?;
        let mut drafted = Vec::with_capacity(k);
        for j in 0..k {
            let t = greedy.sample(&self.draft.ctx, dbatch.n_tokens() - 1);
            drafted.push(t);
            if j + 1 < k {
                decode_one(self.draft, t, dbatch)?;
            }
        }
        Ok(drafted)
    }
}

#[cfg(test)]
mod max_new_tests {
    use super::{max_new_tokens, turn_limit};
    use dn_core::chat::ChatRequest;

    #[test]
    fn no_limit_asked_gives_half_the_window_within_what_is_left() {
        assert_eq!(max_new_tokens(None, 32768, 25975), 16384);
        // A small window still gets room for an answer, but never more than is left.
        assert_eq!(max_new_tokens(None, 8192, 6000), 6000);
        assert_eq!(max_new_tokens(None, 8192, 1000), 1000);
        // A limit the caller names is theirs, within the room.
        assert_eq!(max_new_tokens(Some(20000), 32768, 25975), 20000);
        assert_eq!(max_new_tokens(Some(30000), 32768, 25975), 25975);
    }

    #[test]
    fn a_chat_request_without_a_limit_is_capped_by_the_turn_limit() {
        // The owner's turn: 32k window, 6793 prompt tokens, no max_tokens.
        let req: ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:x", "messages": [], "caller": "chat.reply"
        }))
        .unwrap();
        assert_eq!(req.max_tokens, None);
        assert_eq!(turn_limit(&req, 32768, 6793), 16384);
        // A prompt that leaves less room than the default leaves less.
        assert_eq!(turn_limit(&req, 32768, 30000), 2768);
    }
}

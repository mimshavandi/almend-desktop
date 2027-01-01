//! `dn` — headless entry point for running, sizing, benchmarking and downloading models
//! (T-INF-01..06).
//!
//! A library, so an add-on build of `dn` (ADR-0013 §1, ADR-0014 §1) is its own small binary
//! that passes its add-ons to [`main_with_addons`]. The open-source `dn` passes none.

mod bench;
mod embed_eval;
mod eval;
#[cfg(feature = "commercial")]
mod node;
mod quality;
mod report;
mod search_eval;
mod setup_eval;

use clap::{Args, Parser, Subcommand, ValueEnum};
use dn_core::chat::{ChatMessage, ChatRequest, Role, StreamEvent};
use dn_core::model::{FitStatus, ModelRef};
use dn_inference::{
    DraftModel, InferenceBackend, KvCacheQuant, LlamaCppBackend, LoadOptions, LoadedModel,
    ModelSpec, MoeOffload, OpenAiCompatBackend, PromptCache, next_event,
};
use dn_models::fit::{GIB, KvType, MemoryKind};
use dn_models::hub::{
    GgufVariant, HubClient, HubConfig, LicenseInfo, LicenseWarning, PullProgress, SearchQuery,
    SearchSort, VariantKind, gguf_variants,
};
use dn_models::{Catalog, Gguf, Machine, ModelFootprint};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "dn",
    version,
    about = "Almend desktop: run, size, benchmark and download models"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Stream a chat completion from a local GGUF (or an OpenAI-compatible server).
    Run(RunArgs),
    /// Estimate whether a GGUF fits this machine and recommend settings.
    Fit(FitArgs),
    /// Measure tokens per second, peak memory and (--quality) a small quality set, in-process
    /// or against an OpenAI-compatible server; writes a JSON report.
    Bench(bench::BenchArgs),
    /// Turn `dn bench` JSON reports into a markdown table.
    BenchReport(report::ReportArgs),
    /// Retrieval quality (English and German), speed and memory of an embedding model.
    BenchEmbed(embed_eval::EmbedArgs),
    /// Keyword (BM25) against hybrid search for past chats and memory with an embedding
    /// model (#517).
    BenchSearch(search_eval::SearchArgs),
    /// Measure what Almend does with a model through its own pipeline: golden prompts,
    /// LongMemEval, speed. Writes one JSON report per run; sends nothing anywhere.
    Eval(eval::EvalArgs),
    /// Run a candidate helper model over the setup-helper golden set (ADR-0029 §6) and judge
    /// every answer by the fixed rules.
    SetupEval(setup_eval::SetupEvalArgs),
    /// The curated model catalogue.
    Models {
        #[command(subcommand)]
        cmd: ModelsCmd,
    },
    /// The Almend Node: the engine run as a service on your own machine.
    #[cfg(feature = "commercial")]
    Node {
        #[command(subcommand)]
        cmd: node::NodeCmd,
    },
}

#[derive(Subcommand)]
enum ModelsCmd {
    /// List catalogue models and whether they are downloaded.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Search Hugging Face for GGUF repos (HF_ENDPOINT selects a mirror).
    Search {
        text: String,
        #[arg(long, value_enum, default_value_t = SortArg::Downloads)]
        sort: SortArg,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// List a Hugging Face repo's GGUF quantisations at a pinned commit, with its licence.
    Files {
        /// `owner/name`.
        repo: String,
        #[arg(long)]
        revision: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show what an `almend://models/add?…` link points at and ask before downloading
    /// (never downloads without an interactive "y").
    Open {
        link: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Download a catalogue model, or a Hugging Face repo's quant (`owner/name --quant Q4_K_M`).
    /// Resumable; every file is checked against its SHA-256.
    Pull {
        /// Catalogue id or Hugging Face `owner/name`.
        id: String,
        /// Quantisation (Hugging Face only), e.g. Q4_K_M.
        #[arg(long)]
        quant: Option<String>,
        /// Exact variant name from `dn models files` (Hugging Face only).
        #[arg(long, conflicts_with = "quant")]
        variant: Option<String>,
        #[arg(long)]
        revision: Option<String>,
        /// Target directory (default: $DN_MODELS_DIR or the platform data dir).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum SortArg {
    Downloads,
    Likes,
    Trending,
    Updated,
}

#[derive(Clone, Copy, ValueEnum)]
enum KvArg {
    F16,
    Q8_0,
    Q4_0,
}

/// Options shared by `run` and `bench` for loading a GGUF. Anything left unset is chosen by
/// the fit estimator (`dn fit`) for this machine, unless `--no-auto`.
#[derive(Args, Clone, Default)]
pub struct LoadArgs {
    /// Context window (default: the fit estimator's choice).
    #[arg(long)]
    ctx: Option<u32>,
    /// Layers on the GPU (default: the fit estimator's choice; all when it fits).
    #[arg(long)]
    gpu_layers: Option<u32>,
    /// Keep MoE experts in CPU RAM: `all` or the number of leading layers.
    #[arg(long)]
    moe_cpu: Option<String>,
    /// KV cache type (default: the fit estimator's choice).
    #[arg(long, value_enum)]
    kv: Option<KvArg>,
    #[arg(long)]
    threads: Option<u32>,
    /// Don't use the fit estimator: llama.cpp defaults (ctx min(train, 8192), all layers on
    /// the GPU, f16 KV).
    #[arg(long)]
    no_auto: bool,
    /// Load even when the fit estimator says the model won't fit.
    #[arg(long)]
    force: bool,
    /// Don't reuse prompt prefixes between requests. By default the model keeps the last
    /// request's tokens, and recent other ones in RAM, so a request that starts like an
    /// earlier one only reads what's new (ADR-0020 §6).
    #[arg(long)]
    no_prompt_cache: bool,
    /// RAM for other requests' saved prompts, in MiB (default: the smaller of 2048 and a
    /// twentieth of this machine's RAM). Embedding models keep no prompt cache.
    #[arg(long, conflicts_with = "no_prompt_cache")]
    prompt_cache_mib: Option<u64>,
    /// Speculative decoding: a smaller GGUF of the same family that drafts tokens for the
    /// model to check (ADR-0020 §6). It must share the model's vocabulary.
    #[arg(long)]
    draft: Option<PathBuf>,
    /// The most tokens the draft model proposes per step (default 8).
    #[arg(long, requires = "draft")]
    draft_max: Option<u32>,
    #[command(flatten)]
    pub accept: Accept,
}

/// What the person accepts from the model check. Blocked models are never loaded.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct Accept {
    /// Load a model whose check found Warnings, such as a file in the Hugging Face cache
    /// that couldn't be checked against its download. A chat template that couldn't be
    /// verified isn't covered: that takes --accept-template.
    #[arg(long = "accept-model-warnings")]
    pub warnings: bool,
    /// Use this chat template, which couldn't be verified against an original, for this
    /// model file: its SHA-256, as the refusal prints it. It's remembered for the file, so
    /// it's needed once; a changed file or another template is refused again. Give it once
    /// per template; a hash given here is accepted for the draft model too if its template
    /// is the same.
    #[arg(long = "accept-template", value_name = "SHA256", value_parser = parse_sha256)]
    pub templates: Vec<String>,
}

fn parse_sha256(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_lowercase();
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err("expected a SHA-256: 64 hexadecimal characters, as the refusal prints it".into())
    }
}

impl LoadArgs {
    /// The model check for `path` and the draft model, if one is given ([`check_model`]).
    pub async fn check(&self, path: &std::path::Path) -> Result<Checked, String> {
        let mut c = check_model(path, &self.accept).await?;
        if let Some(d) = &self.draft {
            c = c.and(check_model(d, &self.accept).await?);
        }
        Ok(c)
    }

    /// `--ctx` as given.
    pub fn ctx(&self) -> Option<u32> {
        self.ctx
    }

    pub fn options(&self) -> Result<LoadOptions, String> {
        let moe_offload = match self.moe_cpu.as_deref() {
            None => MoeOffload::None,
            Some("all") => MoeOffload::All,
            Some(n) => MoeOffload::FirstLayers(
                n.parse()
                    .map_err(|_| format!("--moe-cpu expects `all` or a number, got `{n}`"))?,
            ),
        };
        Ok(LoadOptions {
            n_ctx: self.ctx,
            gpu_layers: self.gpu_layers,
            moe_offload,
            kv_cache: match self.kv {
                None | Some(KvArg::F16) => KvCacheQuant::F16,
                Some(KvArg::Q8_0) => KvCacheQuant::Q8_0,
                Some(KvArg::Q4_0) => KvCacheQuant::Q4_0,
            },
            threads: self.threads,
            prompt_cache: match (self.no_prompt_cache, self.prompt_cache_mib) {
                (true, _) => PromptCache::off(),
                (false, Some(mib)) => PromptCache {
                    enabled: true,
                    ram_bytes: mib.saturating_mul(1 << 20),
                },
                (false, None) => PromptCache::for_ram(dn_models::total_ram()),
            },
            draft: self.draft.as_ref().map(|p| DraftModel {
                path: p.clone(),
                max_tokens: self.draft_max.unwrap_or(DraftModel::DEFAULT_MAX_TOKENS),
            }),
            ..Default::default()
        })
    }

    /// [`options`](Self::options) with every unset value taken from the fit estimator for
    /// `path` on this machine. Refuses a model that won't fit unless `--force`.
    pub fn auto_options(
        &self,
        path: &std::path::Path,
    ) -> Result<(LoadOptions, Option<dn_models::fit::Estimate>), String> {
        if self.no_auto {
            return Ok((self.options()?, None));
        }
        let g = Gguf::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let fp = ModelFootprint::from_gguf(&g);
        self.plan(
            &path.display().to_string(),
            &fp,
            &machine(None, None, false),
        )
        .map(|(o, e)| (o, Some(e)))
    }

    /// Settings for `fp` on `mach`. With `--ctx` and/or `--kv` the estimate (status,
    /// placement) is recomputed for exactly those values; otherwise the estimator's
    /// recommendation is used. Refuses a model that won't fit unless `--force`.
    fn plan(
        &self,
        label: &str,
        fp: &ModelFootprint,
        mach: &Machine,
    ) -> Result<(LoadOptions, dn_models::fit::Estimate), String> {
        let mut opts = self.options()?;
        // Embedding models keep no prompt cache, as the estimate assumes (#607).
        if fp.embedding {
            opts.prompt_cache = PromptCache::off();
        }
        // The estimate counts the prompt cache the user chose (#607).
        let mach = &match (self.no_prompt_cache, self.prompt_cache_mib) {
            (true, _) => mach.with_prompt_cache_cap(0),
            (false, Some(mib)) => mach.with_prompt_cache_cap(mib.saturating_mul(1 << 20)),
            (false, None) => *mach,
        };
        let report = dn_models::fit(fp, mach);
        // The estimator models f16 and q8_0 KV; q4_0 is planned as q8_0 (conservative).
        let user_kv = self.kv.map(|k| match k {
            KvArg::F16 => KvType::F16,
            KvArg::Q8_0 | KvArg::Q4_0 => KvType::Q8_0,
        });
        let est = match (self.ctx, user_kv) {
            (None, None) => report.recommended.clone(),
            (ctx, kv) => {
                let ctx = ctx.unwrap_or(report.recommended.n_ctx);
                let at = |kv| dn_models::fit::estimate(fp, mach, ctx, kv);
                match kv {
                    Some(kv) => at(kv),
                    // f16 unless q8_0 fits clearly better at this context.
                    None => {
                        let (f, q) = (at(KvType::F16), at(KvType::Q8_0));
                        let rank = |s: FitStatus| match s {
                            FitStatus::Ready => 0,
                            FitStatus::Caution => 1,
                            FitStatus::MemoryPressure => 2,
                            FitStatus::MemoryBlocked => 3,
                        };
                        if rank(q.status) < rank(f.status) {
                            q
                        } else {
                            f
                        }
                    }
                }
            }
        };
        if est.status == FitStatus::MemoryBlocked && !self.force {
            let hint = report
                .suggested_quant
                .as_deref()
                .map(|q| format!(" Try a smaller quant ({q})."))
                .unwrap_or_default();
            return Err(format!(
                "{label} won't fit in this machine's memory at ctx {} (needs {}, budget {}).{hint} \
                 `dn fit` shows the details; --force loads anyway.",
                est.n_ctx,
                gib(est.need_bytes),
                gib(est.budget_bytes)
            ));
        }
        Ok((self.apply_fit(opts, &est, fp.n_layer), est))
    }

    /// Fill what the user didn't set from `est`.
    fn apply_fit(
        &self,
        mut opts: LoadOptions,
        est: &dn_models::fit::Estimate,
        n_layer: u32,
    ) -> LoadOptions {
        if self.ctx.is_none() {
            opts.n_ctx = Some(est.n_ctx);
        }
        if self.gpu_layers.is_none() {
            opts.gpu_layers = est.placement.gpu_layers;
        }
        if self.moe_cpu.is_none() && est.placement.moe_cpu_layers > 0 {
            opts.moe_offload = if est.placement.moe_cpu_layers >= n_layer {
                MoeOffload::All
            } else {
                MoeOffload::FirstLayers(est.placement.moe_cpu_layers)
            };
        }
        if self.kv.is_none() {
            opts.kv_cache = match est.kv {
                KvType::F16 => KvCacheQuant::F16,
                KvType::Q8_0 => KvCacheQuant::Q8_0,
            };
        }
        opts
    }

    /// Same arguments with `--ctx` set (bench sizes its context to the run).
    pub fn with_ctx(&self, ctx: u32) -> Self {
        Self {
            ctx: Some(ctx),
            ..self.clone()
        }
    }
}

#[derive(Args)]
struct RunArgs {
    /// GGUF path or catalogue id; with --endpoint, the server's model name.
    #[arg(long, short)]
    model: String,
    prompt: String,
    /// OpenAI-compatible base URL, e.g. http://localhost:11434/v1 (Ollama).
    #[arg(long)]
    endpoint: Option<String>,
    /// Environment variable holding the endpoint's API key.
    #[arg(long)]
    api_key_env: Option<String>,
    #[arg(long)]
    system: Option<String>,
    #[arg(long)]
    max_tokens: Option<u32>,
    #[arg(long)]
    temperature: Option<f32>,
    /// JSON file with an array of tools: [{"name", "description", "input_schema"}].
    #[arg(long)]
    tools: Option<PathBuf>,
    /// Thinking for reasoning models. `auto` thinks here, since `dn run` output is prose
    /// for you (caller `chat.reply`); `off` pre-fills an empty think block.
    #[arg(long, value_enum, default_value_t = Think::Auto)]
    think: Think,
    /// Print load time, token counts and speed to stderr.
    #[arg(long, short)]
    verbose: bool,
    #[command(flatten)]
    load: LoadArgs,
}

#[derive(Clone, Copy, ValueEnum)]
enum Think {
    Auto,
    On,
    Off,
}

#[derive(Args)]
struct FitArgs {
    /// GGUF path, downloaded catalogue id, or Hugging Face `owner/name` (read remotely: only
    /// the GGUF header is fetched).
    model: String,
    /// Hugging Face: quant to check (default: every quant, estimated from one header).
    #[arg(long)]
    quant: Option<String>,
    /// Hugging Face: exact variant name from `dn models files`.
    #[arg(long, conflicts_with = "quant")]
    variant: Option<String>,
    #[arg(long)]
    revision: Option<String>,
    /// Override detected RAM (GiB).
    #[arg(long)]
    ram_gb: Option<f64>,
    /// Pretend a discrete GPU with this much VRAM (GiB).
    #[arg(long)]
    vram_gb: Option<f64>,
    /// Treat memory as unified (Apple Silicon) even if not detected.
    #[arg(long)]
    unified: bool,
    #[arg(long)]
    json: bool,
}

/// Resolve a path or a downloaded catalogue id.
///
/// Every model the command line and the Node load comes through here, so a model on Almend's
/// list of blocked models (#1248) is refused here, however it was named.
pub fn resolve_model(s: &str) -> Result<PathBuf, String> {
    resolve_model_with(s, &dn_tools::blocked_models::shipped())
}

fn resolve_model_with(
    s: &str,
    blocked: &dn_tools::blocked_models::Status,
) -> Result<PathBuf, String> {
    let p = PathBuf::from(s);
    if p.is_file() {
        blocked.refuse_path(&p)?;
        return Ok(p);
    }
    if let Some(e) = Catalog::builtin().get(s) {
        blocked.refuse(&e.repo, Some(&e.sha256))?;
        let p = dn_models::download::default_models_dir().join(&e.file);
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!(
            "`{s}` is not downloaded yet: run `dn models pull {s}`"
        ));
    }
    Err(format!("no such file or catalogue id: {s}"))
}

/// The model check (#421) before a local model loads: every part, its chat template and,
/// in the Hugging Face cache, its hash. Blocked findings always refuse the model; Warnings
/// refuse it unless `accept_warnings`. A copy of a catalogue model whose template differs
/// from the original loads with the original, read once from the Hub and kept in the models
/// folder. A file in the Hugging Face cache is compared with the hash the Hub lists for it.
/// Results are kept in the models folder too, so a model is hashed once and again only when
/// it changes.
pub async fn check_model(path: &std::path::Path, accept: &Accept) -> Result<Checked, String> {
    check_model_from(path, accept, true).await
}

/// [`check_model`] without the Hub: only what is on this computer (the results and original
/// templates kept in the models folder, the file itself). For a Node that starts unattended
/// and must not make a request nobody asked for.
pub async fn check_model_offline(
    path: &std::path::Path,
    accept: &Accept,
) -> Result<Checked, String> {
    check_model_from(path, accept, false).await
}

async fn check_model_from(
    path: &std::path::Path,
    accept: &Accept,
    hub: bool,
) -> Result<Checked, String> {
    let dir = dn_models::download::default_models_dir();
    let cache = dn_models::check::CheckCache::open(Some(dir.join(".model-checks.json")));
    let accepted =
        dn_models::check::TemplateAcceptances::open(Some(dir.join(".accepted-templates.json")));
    let mut origin = dn_models::check::origin_of(
        path,
        dn_models::cache::hf_cache_dir().as_deref(),
        Some(&dir),
    );
    origin.render = Some(dn_inference::llamacpp::render_probes);
    if hub {
        match dn_models::hub::HubClient::new(dn_models::hub::HubConfig::from_env()) {
            Ok(hub) => {
                if let Err(e) = dn_models::check::ensure_original(path, &origin, &hub).await {
                    eprintln!("[dn] model check: {e}");
                }
                // One listing request, only when there's no stored result.
                if let Some(hf) = origin.hf_cache.clone()
                    && cache.needs_hub(path, &origin)
                {
                    origin.hub_sha256 = dn_models::check::hub_hashes(path, &hf, &hub).await;
                }
            }
            Err(e) => eprintln!("[dn] model check: {e}"),
        }
    }
    check_model_with(path, accept, &cache, &accepted, origin)
}

/// One model that passed the check.
struct CheckedModel {
    path: PathBuf,
    origin: dn_models::check::Origin,
    key: dn_models::check::CheckKey,
    /// The original template to load it with (its SHA-256), when its own differs.
    template: Option<String>,
    /// SHA-256 of its own template as the check read it, when that is the one used. The engine
    /// verifies it at load (#616).
    checked_template: Option<String>,
}

/// Models that passed the check (the model, and the draft model if there is one).
/// [`Checked::confirm`] right before loading makes sure the files are still the ones
/// checked, and gives the chat template to load the model with.
pub struct Checked(Vec<CheckedModel>);

impl Checked {
    /// [`confirm`](Self::confirm), and sets what the engine needs to load the model as checked:
    /// the original template, or the hash its own must have at load.
    pub fn confirm_load(&self, opts: &mut LoadOptions) -> Result<(), String> {
        opts.chat_template = self.confirm()?;
        // Nothing is verified when the original is handed over as text; else exactly what the
        // check read: a hash, or that the model had no template.
        opts.checked_template = match (&opts.chat_template, self.0.first()) {
            (Some(_), _) | (None, None) => None,
            (None, Some(m)) => Some(match &m.checked_template {
                Some(sha) => dn_inference::CheckedTemplate::Sha256(sha.clone()),
                None => dn_inference::CheckedTemplate::Absent,
            }),
        };
        Ok(())
    }

    /// `Ok(Some(template))`: load the model with this template (its original) instead of its
    /// own; `Ok(None)`: with its own.
    pub fn confirm(&self) -> Result<Option<String>, String> {
        for m in &self.0 {
            if !dn_models::check::still_same(&m.path, &m.origin, &m.key) {
                return Err(format!(
                    "{} changed after it was checked, so it isn't loaded. Run the command again.",
                    m.path.display()
                ));
            }
        }
        let Some(first) = self.0.first() else {
            return Ok(None);
        };
        match (&first.template, first.origin.originals.as_deref()) {
            (None, _) => Ok(None),
            (Some(sha), Some(dir)) => dn_models::check::read_original(dir, sha)
                .map(Some)
                .ok_or_else(|| {
                    format!(
                        "{}: the original chat template it needs is missing. Run the command again.",
                        first.path.display()
                    )
                }),
            (Some(_), None) => Err("the original chat template has nowhere to be kept".into()),
        }
    }

    fn and(mut self, other: Checked) -> Self {
        self.0.extend(other.0);
        self
    }
}

/// [`check_model`] with a given result cache and origin (for tests).
fn check_model_with(
    path: &std::path::Path,
    accept: &Accept,
    cache: &dn_models::check::CheckCache,
    accepted: &dn_models::check::TemplateAcceptances,
    origin: dn_models::check::Origin,
) -> Result<Checked, String> {
    use dn_models::check::{self, OnWarnings, Severity, Verdict};
    let on = if accept.warnings {
        OnWarnings::Accept
    } else {
        OnWarnings::Refuse
    };
    // The templates given now, and the one accepted earlier for exactly these files.
    let files = check::CheckKey::of(path, &origin).map(|k| k.files).ok();
    if let Some(e) = accepted.load_error() {
        eprintln!("[dn] model check: accepted templates ignored: {e}");
    }
    let mut templates = accept.templates.clone();
    templates.extend(files.as_deref().and_then(|f| accepted.accepted(f)));
    let verdict = check::gate(path, &origin, cache, on, &templates, |_| {});
    if let Some(e) = cache.take_save_error() {
        eprintln!("[dn] {e}");
    }
    match verdict {
        Verdict::Load(r, key) => {
            if let Some(sha) = check::unverified_template(&r) {
                if accept.templates.iter().any(|t| t == sha) {
                    // Remembered for the files that were checked.
                    match accepted.accept(&key.files, sha) {
                        Ok(()) => eprintln!(
                            "[dn] model check: chat template {sha} accepted for {}, and remembered for this file.",
                            path.display()
                        ),
                        Err(e) => eprintln!("[dn] {e}"),
                    }
                } else {
                    eprintln!(
                        "[dn] model check: chat template {sha} was accepted earlier for {}.",
                        path.display()
                    );
                }
            }
            for f in &r.findings {
                let what = if f.severity == Severity::Info {
                    "note"
                } else if check::UNVERIFIED_TEMPLATE.contains(&f.code.as_str()) {
                    "accepted template"
                } else {
                    "accepted warning"
                };
                eprintln!(
                    "[dn] model check: {what}: {} ({}) [{}]",
                    f.reason, f.detail, f.code
                );
            }
            Ok(Checked(vec![CheckedModel {
                path: path.to_path_buf(),
                origin,
                key: *key,
                template: r.template,
                checked_template: r.checked_template,
            }]))
        }
        Verdict::Refuse(r) => Err(format!(
            "{} was checked for known issues and isn't loaded:\n{}\n{}",
            path.display(),
            check::reasons(&r),
            refusal_help(&r, accept)
        )),
    }
}

/// What the person can do about a refusal: nothing for Blocked; else the flags it needs.
fn refusal_help(r: &dn_models::check::Report, accept: &Accept) -> String {
    use dn_models::check::{self, Severity, State};
    if r.state == State::Blocked {
        return "This can't be overridden.".into();
    }
    let mut help = vec![];
    if let Some(sha) = check::unverified_template(r) {
        help.push(format!(
            "Its chat template has SHA-256 {sha}. To use exactly this template for this file, pass --accept-template {sha}."
        ));
    }
    let others = r.findings.iter().any(|f| {
        f.severity == Severity::Warning && !check::UNVERIFIED_TEMPLATE.contains(&f.code.as_str())
    });
    if others && !accept.warnings {
        help.push("To load it despite the other Warnings, pass --accept-model-warnings.".into());
    }
    help.join("\n")
}

fn gib(b: u64) -> String {
    format!("{:.2} GiB", b as f64 / GIB as f64)
}

async fn run(a: RunArgs) -> Result<(), String> {
    let mut messages = vec![];
    if let Some(s) = &a.system {
        messages.push(ChatMessage::text(Role::System, s));
    }
    messages.push(ChatMessage::text(Role::User, &a.prompt));
    let tools: Vec<dn_core::chat::ToolSpec> = match &a.tools {
        Some(p) => serde_json::from_str(
            &std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        )
        .map_err(|e| format!("{}: {e}", p.display()))?,
        None => vec![],
    };
    let t0 = std::time::Instant::now();
    let mut stream = if let Some(ep) = &a.endpoint {
        let key = match &a.api_key_env {
            Some(v) => Some(std::env::var(v).map_err(|_| format!("${v} is not set"))?),
            None => None,
        };
        let spec = ModelSpec::endpoint(ep, &a.model, key);
        let m = LoadedModel::load(
            Arc::new(OpenAiCompatBackend::new()),
            &spec,
            &a.load.options()?,
        )
        .await
        .map_err(|e| e.to_string())?;
        let r = ModelRef::Remote {
            endpoint_id: "cli".into(),
            model_id: a.model.clone(),
        };
        chat(&m, r, messages, tools, &a)
    } else {
        let path = resolve_model(&a.model)?;
        let checked = a.load.check(&path).await?;
        let spec = ModelSpec::gguf(&path);
        let backend = Arc::new(LlamaCppBackend::new());
        let (mut opts, report) = a.load.auto_options(&path)?;
        if let Some(r) = &report
            && r.status != FitStatus::Ready
        {
            eprintln!("[dn] fit: {} (see `dn fit`)", status_label(r.status));
        }
        checked.confirm_load(&mut opts)?;
        let m = LoadedModel::load(backend.clone(), &spec, &opts)
            .await
            .map_err(|e| e.to_string())?;
        if a.verbose {
            eprintln!(
                "[dn] settings: ctx {} · kv {:?} · gpu layers {} · moe {:?}{}",
                opts.n_ctx
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "default".into()),
                opts.kv_cache,
                opts.gpu_layers
                    .map(|g| g.to_string())
                    .unwrap_or_else(|| "all".into()),
                opts.moe_offload,
                if report.is_some() {
                    " (fit estimator)"
                } else {
                    ""
                }
            );
            let info = backend.model_info(m.handle()).map_err(|e| e.to_string())?;
            eprintln!(
                "[dn] loaded {} ({}, {} layers, ctx {}) in {:.2}s; gpu offload: {}",
                path.display(),
                gib(info.size_bytes),
                info.n_layer,
                info.n_ctx,
                t0.elapsed().as_secs_f64(),
                LlamaCppBackend::supports_gpu()
            );
            eprintln!(
                "[dn] prompt reuse: {}; draft model: {}",
                info.prompt_reuse,
                info.draft.as_deref().unwrap_or("none")
            );
        }
        let r = ModelRef::Local {
            model_id: spec.model_id.clone(),
        };
        chat(&m, r, messages, tools, &a)
    };
    let t1 = std::time::Instant::now();
    let mut first: Option<f64> = None;
    let mut out = std::io::stdout().lock();
    let mut in_reasoning = false;
    while let Some(ev) = next_event(&mut stream).await {
        match ev.map_err(|e| e.to_string())? {
            StreamEvent::TextDelta { text } => {
                if in_reasoning {
                    in_reasoning = false;
                    let _ = writeln!(out, "\x1b[0m");
                }
                first.get_or_insert(t1.elapsed().as_secs_f64());
                let _ = write!(out, "{}", printable(&text));
                let _ = out.flush();
            }
            StreamEvent::ReasoningDelta { text } => {
                if !in_reasoning {
                    in_reasoning = true;
                    let _ = write!(out, "\x1b[2m");
                }
                first.get_or_insert(t1.elapsed().as_secs_f64());
                let _ = write!(out, "{}", printable(&text));
                let _ = out.flush();
            }
            StreamEvent::ToolCall { call } => {
                let _ = writeln!(
                    out,
                    "\n[tool call] {} {}",
                    printable(&call.name),
                    printable(&call.arguments.to_string())
                );
            }
            // `dn run` never asks for the provider's own search; a call's progress is for a UI.
            StreamEvent::ToolCallProgress { .. }
            | StreamEvent::ToolCallRefused { .. }
            | StreamEvent::WebCitations { .. }
            | StreamEvent::WebSearchRan
            | StreamEvent::SearchSuggestions { .. }
            | StreamEvent::ProviderState { .. } => {}
            StreamEvent::Done {
                finish_reason,
                usage,
            } => {
                let _ = writeln!(out);
                if a.verbose {
                    let total = t1.elapsed().as_secs_f64();
                    let ttft = first.unwrap_or(total);
                    let gen_s = (total - ttft).max(1e-9);
                    eprintln!(
                        "[dn] {:?}: {} prompt + {} generated tokens; first token {:.0} ms; {:.1} tok/s",
                        finish_reason,
                        usage.input_tokens,
                        usage.output_tokens,
                        ttft * 1e3,
                        usage.output_tokens.saturating_sub(1) as f64 / gen_s
                    );
                }
            }
        }
    }
    Ok(())
}

fn chat<B: InferenceBackend>(
    m: &LoadedModel<B>,
    model: ModelRef,
    messages: Vec<ChatMessage>,
    tools: Vec<dn_core::chat::ToolSpec>,
    a: &RunArgs,
) -> dn_core::chat::EventStream {
    use dn_core::chat::ChatModel;
    m.chat(ChatRequest {
        thinking: None,
        model,
        messages,
        tools,
        max_tokens: a.max_tokens,
        temperature: a.temperature,
        response_schema: None,
        reasoning: match a.think {
            Think::Auto => dn_core::chat::Reasoning::Auto,
            Think::On => dn_core::chat::Reasoning::On,
            Think::Off => dn_core::chat::Reasoning::Off,
        },
        // A person reads this answer, like a chat reply.
        caller: "chat.reply".into(),
        cache_prefix: None,
        adapter: None,
        native_web_search: None,
    })
}

/// This machine, refined with what llama.cpp reports about GPUs.
/// GPUs llama.cpp reports in this build, for [`dn_models::compute::plan`].
pub fn gpus() -> Vec<dn_models::compute::Gpu> {
    let devs = LlamaCppBackend::devices().unwrap_or_default();
    dn_models::compute::gpus_from(
        LlamaCppBackend::GPU_BACKEND.unwrap_or("GPU"),
        devs.iter().map(|d| {
            (
                d.name.as_str(),
                d.description.as_str(),
                d.kind.as_str(),
                d.memory_total,
            )
        }),
    )
}

/// This machine and where models run on it.
pub fn compute() -> (Machine, dn_models::compute::Compute) {
    dn_models::compute::plan(
        dn_models::detect_machine(),
        &gpus(),
        LlamaCppBackend::GPU_BACKEND.is_some(),
    )
}

pub fn machine(ram_gb: Option<f64>, vram_gb: Option<f64>, unified: bool) -> Machine {
    let (mut m, _) = compute();
    if let Some(r) = ram_gb {
        m.total_ram = (r * GIB as f64) as u64;
        if let MemoryKind::Unified { gpu_budget } = &mut m.memory {
            *gpu_budget = None;
        }
    }
    if unified {
        m.memory = MemoryKind::Unified { gpu_budget: None };
    }
    if let Some(v) = vram_gb {
        m.memory = MemoryKind::Discrete {
            vram: (v * GIB as f64) as u64,
        };
    }
    m
}

fn is_local_model(s: &str) -> bool {
    s.to_ascii_lowercase().ends_with(".gguf")
        || PathBuf::from(s).exists()
        || Catalog::builtin().get(s).is_some()
        || dn_models::hub::validate_repo_id(s).is_err()
}

async fn fit_cmd(a: FitArgs) -> Result<(), String> {
    let mach = machine(a.ram_gb, a.vram_gb, a.unified);
    if !is_local_model(&a.model) {
        return remote_fit(&a, &mach).await;
    }
    let path = resolve_model(&a.model)?;
    let g = Gguf::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let fp = ModelFootprint::from_gguf(&g);
    print_fit(&path.display().to_string(), g.arch(), &fp, &mach, a.json)
}

/// Fit for a Hugging Face repo without downloading it: GGUF header via range reads.
async fn remote_fit(a: &FitArgs, mach: &Machine) -> Result<(), String> {
    let hub = hub_client().await?;
    let info = hub
        .repo(&a.model, a.revision.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let variants = hub
        .variants(&a.model, &info.sha)
        .await
        .map_err(|e| e.to_string())?;
    let models: Vec<&GgufVariant> = variants
        .iter()
        .filter(|v| v.kind == VariantKind::Model)
        .collect();
    let chosen = models.iter().find(|v| match (&a.quant, &a.variant) {
        (_, Some(n)) => &v.name == n,
        (Some(q), _) => v
            .quant
            .as_deref()
            .is_some_and(|x| x.eq_ignore_ascii_case(q)),
        _ => false,
    });
    if a.quant.is_some() || a.variant.is_some() {
        let v = chosen.ok_or("no such variant (see `dn models files`)")?;
        let fp = hub.footprint(&info, v).await.map_err(|e| e.to_string())?;
        let label = format!("{}@{} {}", info.id, &info.sha[..12], v.name);
        return print_fit(&label, "", &fp, mach, a.json);
    }
    // Every quant: one header (the smallest variant), scaled to the others' sizes.
    let base = models.first().ok_or("no GGUF model variants")?;
    let fp = hub
        .footprint(&info, base)
        .await
        .map_err(|e| e.to_string())?;
    let rows: Vec<_> = models
        .iter()
        .map(|v| {
            let est = dn_models::hub::estimate_variant(&fp, base, v);
            (*v, est.fit(mach))
        })
        .collect();
    if a.json {
        let v: Vec<_> = rows
            .iter()
            .map(|(v, r)| serde_json::json!({"variant": v.name, "quant": v.quant, "size": v.total_size, "estimated": r.estimated, "report": r.value}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    println!(
        "{}@{} ({} header read; others estimated from file size)",
        info.id,
        &info.sha[..12],
        base.name
    );
    println!("machine   {} RAM\n", gib(mach.total_ram));
    println!(
        "{:<48} {:<9} {:>9}  {:<34} ctx",
        "variant", "quant", "size", "status"
    );
    for (v, r) in rows {
        println!(
            "{:<48} {:<9} {:>9}  {:<34} {}{}",
            v.name,
            v.quant.as_deref().unwrap_or("-"),
            format!("{:.2} GB", v.total_size as f64 / 1e9),
            status_label(r.value.status),
            r.value.recommended.n_ctx,
            if r.estimated { "  (estimated)" } else { "" }
        );
    }
    Ok(())
}

fn print_fit(
    label: &str,
    arch: &str,
    fp: &ModelFootprint,
    mach: &Machine,
    json: bool,
) -> Result<(), String> {
    let mach = *mach;
    let report = dn_models::fit(fp, &mach);
    if json {
        let v =
            serde_json::json!({"model": label, "footprint": fp, "machine": mach, "report": report});
        println!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let r = &report.recommended;
    let mem = match mach.memory {
        MemoryKind::Unified { gpu_budget } => format!(
            "unified, GPU budget {}",
            gpu_budget.map(gib).unwrap_or_else(|| "estimated".into())
        ),
        MemoryKind::CpuOnly => "CPU only".into(),
        MemoryKind::Discrete { vram } => format!("discrete GPU, {} VRAM", gib(vram)),
    };
    println!("model     {label}");
    println!(
        "          {} {} · {:.2}B params · {} layers · train ctx {}{}",
        arch,
        fp.quant.as_deref().unwrap_or("?"),
        fp.n_params as f64 / 1e9,
        fp.n_layer,
        fp.n_ctx_train,
        if fp.is_moe() {
            format!(" · MoE, experts {}", gib(fp.expert_bytes))
        } else {
            String::new()
        }
    );
    println!("machine   {} RAM ({mem})", gib(mach.total_ram));
    // This machine's real hardware, even when --ram-gb / --vram-gb size for another one.
    println!("runs on   {}", compute().1.describe());
    println!("status    {}", status_label(report.status));
    println!(
        "settings  ctx {} · kv {} · gpu layers {} · moe experts on CPU: {} layers",
        r.n_ctx,
        match r.kv {
            KvType::F16 => "f16",
            KvType::Q8_0 => "q8_0",
        },
        r.placement
            .gpu_layers
            .map(|g| g.to_string())
            .unwrap_or_else(|| "all".into()),
        r.placement.moe_cpu_layers
    );
    if let Some(p) = report.moe_preset {
        println!(
            "preset    {} (experts of {} of {} layers in CPU RAM; attention and shared layers on the GPU)",
            match p {
                dn_models::fit::MoePreset::ExpertsInRam => "MoE: experts in RAM",
                dn_models::fit::MoePreset::SomeExpertsInRam => "MoE: some experts in RAM",
            },
            r.placement.moe_cpu_layers,
            fp.n_layer
        );
    }
    let split = r.placement.is_split();
    println!(
        "memory    weights {} + kv {} + overhead {} = {}; {}budget {} ({:.0}% used)",
        gib(r.weight_bytes),
        gib(r.kv_bytes),
        gib(r.overhead_bytes),
        gib(r.need_bytes),
        if split {
            "split across GPU + RAM; GPU "
        } else {
            ""
        },
        gib(r.budget_bytes),
        r.ratio * 100.0
    );
    if let Some(q) = &report.suggested_quant {
        println!("suggest   {q}");
    }
    for n in &report.notes {
        println!("note      {n}");
    }
    Ok(())
}

fn status_label(s: FitStatus) -> &'static str {
    match s {
        FitStatus::Ready => "ready",
        FitStatus::Caution => "caution (fits, little headroom)",
        FitStatus::MemoryPressure => "memory pressure (will swap; slow)",
        FitStatus::MemoryBlocked => "blocked (does not fit)",
    }
}

/// Hub client from `HF_ENDPOINT`, with `HF_TOKEN` or the keychain token if present.
async fn hub_client() -> Result<HubClient, String> {
    let mut cfg = HubConfig::from_env();
    match std::env::var("HF_TOKEN").ok().filter(|t| !t.is_empty()) {
        Some(t) => cfg = cfg.with_token(t.into()),
        None => {
            let store =
                dn_secrets::AsyncSecrets::new(Arc::new(dn_secrets::KeyringStore::default()));
            cfg = cfg.with_token_from(&store).await;
        }
    }
    HubClient::new(cfg).map_err(|e| e.to_string())
}

fn license_line(l: &LicenseInfo, card: &str) -> String {
    let id = l.name.as_deref().or(l.id.as_deref()).unwrap_or("none");
    let warn = match l.warning {
        None => String::new(),
        Some(LicenseWarning::Missing) => "  ⚠ no licence in the model card".into(),
        Some(LicenseWarning::NonCommercial) => "  ⚠ non-commercial / research licence".into(),
        Some(LicenseWarning::Custom) => "  ⚠ custom licence: read the model card".into(),
        Some(LicenseWarning::UsePolicy) => "  (acceptable-use policy applies: see the card)".into(),
    };
    format!("licence: {id}{warn}\nmodel card: {card}")
}

fn progress_printer() -> impl FnMut(u64, u64) + Send {
    let mut last = std::time::Instant::now();
    move |done: u64, total: u64| {
        if last.elapsed().as_millis() > 500 || done == total {
            last = std::time::Instant::now();
            eprint!(
                "\r  {:>6.1}%  {:.0}/{:.0} MB",
                done as f64 * 100.0 / total.max(1) as f64,
                done as f64 / 1e6,
                total as f64 / 1e6
            );
        }
    }
}

async fn hub_pull(
    repo: &str,
    quant: Option<String>,
    variant: Option<String>,
    revision: Option<String>,
    dir: PathBuf,
) -> Result<(), String> {
    let hub = hub_client().await?;
    let info = hub
        .repo(repo, revision.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let files = hub
        .files(repo, &info.sha)
        .await
        .map_err(|e| e.to_string())?;
    let variants = gguf_variants(&files);
    let pick = |v: &&GgufVariant| match (&quant, &variant) {
        (_, Some(n)) => &v.name == n,
        (Some(q), _) => {
            v.kind == VariantKind::Model
                && v.quant
                    .as_deref()
                    .is_some_and(|x| x.eq_ignore_ascii_case(q))
        }
        _ => false,
    };
    let matches: Vec<&GgufVariant> = variants.iter().filter(pick).collect();
    let v = match matches.as_slice() {
        [v] => *v,
        [] => {
            return Err(format!(
                "pick one with --quant or --variant; available: {}",
                variants
                    .iter()
                    .map(|v| v.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        _ => {
            return Err(format!(
                "--quant matches several variants, use --variant: {}",
                matches
                    .iter()
                    .map(|v| v.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    };
    eprintln!(
        "pulling {repo}@{} {} ({:.2} GB, {} file(s)) → {}\n{}",
        &info.sha[..12],
        v.name,
        v.total_size as f64 / 1e9,
        v.files.len(),
        dir.display(),
        license_line(&info.license, &info.card_url)
    );
    let mut print = progress_printer();
    let p = hub
        .pull(&info, v, &dir, &mut |pr: PullProgress| {
            print(pr.done_bytes, pr.total_bytes)
        })
        .await
        .map_err(|e| e.to_string())?;
    eprintln!("\nverified sha256 of {} file(s)", v.files.len());
    println!("{}", p.display());
    Ok(())
}

fn fit_label(f: Option<&dn_models::hub::Estimated<dn_models::FitReport>>) -> String {
    match f {
        None => "fit unknown".into(),
        Some(e) => format!(
            "{}{}",
            status_label(e.value.status),
            if e.estimated { ", estimated" } else { "" }
        ),
    }
}

async fn open_link(link: &str, dir: Option<PathBuf>) -> Result<(), String> {
    use dn_models::link::{AddModelLink, PlanWarning};
    use std::io::{BufRead, IsTerminal};
    let l = AddModelLink::parse(link).map_err(|e| e.to_string())?;
    let hub = hub_client().await?;
    let plan = l
        .resolve(&hub, &machine(None, None, false))
        .await
        .map_err(|e| e.to_string())?;
    println!("{} @ {}", plan.info.id, plan.info.sha);
    println!("{}", license_line(&plan.info.license, &plan.info.card_url));
    for w in &plan.warnings {
        match w {
            PlanWarning::Gated => {
                println!("⚠ gated: needs your Hugging Face token and accepted terms")
            }
            PlanWarning::Unverifiable => println!("⚠ no sha256 on the Hub: cannot be downloaded"),
            PlanWarning::FitUnknown => println!("⚠ couldn't read the GGUF header: no fit status"),
            PlanWarning::License(_) => {}
        }
    }
    let Some(v) = plan.selected_variant() else {
        println!("\nthe link doesn't pick one variant; choose with:");
        for (v, fit) in plan.variants.iter().zip(&plan.fits) {
            if v.kind != VariantKind::Model {
                continue;
            }
            println!(
                "  dn models pull {} --variant {} --revision {}   ({:.2} GB, {})",
                plan.info.id,
                v.name,
                plan.info.sha,
                v.total_size as f64 / 1e9,
                fit_label(fit.as_ref())
            );
        }
        return Ok(());
    };
    println!(
        "\n{}  {:.2} GB in {} file(s)",
        v.name,
        v.total_size as f64 / 1e9,
        v.files.len()
    );
    println!("fit on this machine: {}", fit_label(plan.selected_fit()));
    if plan.warnings.contains(&PlanWarning::Unverifiable) {
        return Err("refusing: a file has no sha256".into());
    }
    if !std::io::stdin().is_terminal() {
        println!("not downloading: confirm interactively (run in a terminal)");
        return Ok(());
    }
    eprint!("download? [y/N] ");
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        println!("cancelled");
        return Ok(());
    }
    let dir = dir.unwrap_or_else(dn_models::download::default_models_dir);
    let mut print = progress_printer();
    let p = hub
        .pull(&plan.info, v, &dir, &mut |pr: PullProgress| {
            print(pr.done_bytes, pr.total_bytes)
        })
        .await
        .map_err(|e| e.to_string())?;
    eprintln!();
    println!("{}", p.display());
    Ok(())
}

async fn models_cmd(cmd: ModelsCmd) -> Result<(), String> {
    let cat = Catalog::builtin();
    match cmd {
        ModelsCmd::Open { link, dir } => open_link(&link, dir).await,
        ModelsCmd::Search {
            text,
            sort,
            limit,
            json,
        } => {
            let hub = hub_client().await?;
            let page = hub
                .search(&SearchQuery {
                    text,
                    sort: match sort {
                        SortArg::Downloads => SearchSort::Downloads,
                        SortArg::Likes => SearchSort::Likes,
                        SortArg::Trending => SearchSort::Trending,
                        SortArg::Updated => SearchSort::Updated,
                    },
                    limit: Some(limit),
                })
                .await
                .map_err(|e| e.to_string())?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&page).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!(
                "{:<56} {:>10} {:>6} {:<14}",
                "repo", "downloads", "likes", "license"
            );
            for r in &page.items {
                println!(
                    "{:<56} {:>10} {:>6} {:<14}{}",
                    r.id,
                    r.downloads,
                    r.likes,
                    r.license.as_deref().unwrap_or("-"),
                    if r.gated { " gated" } else { "" }
                );
            }
            Ok(())
        }
        ModelsCmd::Files {
            repo,
            revision,
            json,
        } => {
            let hub = hub_client().await?;
            let info = hub
                .repo(&repo, revision.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let variants = gguf_variants(
                &hub.files(&repo, &info.sha)
                    .await
                    .map_err(|e| e.to_string())?,
            );
            if json {
                let v = serde_json::json!({"repo": info, "variants": variants});
                println!(
                    "{}",
                    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!(
                "{repo} @ {}{}",
                info.sha,
                if info.gated { " (gated)" } else { "" }
            );
            println!("{}\n", license_line(&info.license, &info.card_url));
            println!(
                "{:<56} {:<10} {:>9} {:>5}",
                "variant", "quant", "size", "parts"
            );
            for v in &variants {
                println!(
                    "{:<56} {:<10} {:>9} {:>5}{}",
                    v.name,
                    v.quant.as_deref().unwrap_or("-"),
                    format!("{:.2} GB", v.total_size as f64 / 1e9),
                    v.files.len(),
                    if v.kind == VariantKind::Projector {
                        " (vision projector)"
                    } else {
                        ""
                    }
                );
            }
            Ok(())
        }
        ModelsCmd::List { json } => {
            let dir = dn_models::download::default_models_dir();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&cat).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!(
                "{:<40} {:>9} {:<8} {:<12} local",
                "id", "size", "quant", "license"
            );
            for m in &cat.models {
                let local =
                    dn_models::download::is_verified(&dir.join(&m.file), m.size, &m.sha256).await;
                println!(
                    "{:<40} {:>9} {:<8} {:<12} {}",
                    m.id,
                    format!("{:.1} GB", m.size as f64 / 1e9),
                    m.quant,
                    m.license,
                    if local { "yes" } else { "" }
                );
            }
            println!("\nmodels dir: {}", dir.display());
            let ours = dn_models::cache::list_downloaded(&dir);
            if !ours.is_empty() {
                println!("\ndownloaded from Hugging Face:");
                for m in &ours {
                    println!(
                        "  {}@{}  {}",
                        m.manifest.repo,
                        &m.manifest.revision[..m.manifest.revision.len().min(12)],
                        m.path.display()
                    );
                }
            }
            let cached = dn_models::cache::discover_default();
            if !cached.is_empty() {
                println!(
                    "\nfound in the Hugging Face cache ({}; read-only, never deleted by dn):",
                    dn_models::cache::hf_cache_dir()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default()
                );
                for m in &cached {
                    println!(
                        "  {:<44} {:<10} {:>9}  {}{}",
                        m.repo,
                        m.variant.quant.as_deref().unwrap_or("-"),
                        format!("{:.2} GB", m.variant.total_size as f64 / 1e9),
                        m.path.display(),
                        if m.variant.kind == VariantKind::Projector {
                            "  (vision projector)"
                        } else {
                            ""
                        }
                    );
                }
            }
            Ok(())
        }
        ModelsCmd::Pull {
            id,
            quant,
            variant,
            revision,
            dir,
        } => {
            let dir = dir.unwrap_or_else(dn_models::download::default_models_dir);
            let blocked = dn_tools::blocked_models::shipped();
            if id.contains('/') {
                blocked.refuse(&id, None)?;
                return hub_pull(&id, quant, variant, revision, dir).await;
            }
            if quant.is_some() || variant.is_some() || revision.is_some() {
                return Err(
                    "--quant/--variant/--revision apply to Hugging Face repos (owner/name)".into(),
                );
            }
            let e = cat
                .get(&id)
                .ok_or_else(|| format!("unknown model `{id}` (see `dn models list`)"))?;
            blocked.refuse(&e.repo, Some(&e.sha256))?;
            eprintln!(
                "pulling {} ({:.2} GB, licence {}) → {}",
                e.id,
                e.size as f64 / 1e9,
                e.license,
                dir.display()
            );
            let client = dn_models::download::client().map_err(|e| e.to_string())?;
            let mut progress = progress_printer();
            let p = dn_models::download::pull(&client, e, &dir, &mut progress)
                .await
                .map_err(|e| e.to_string())?;
            eprintln!("\nverified sha256 {}", e.sha256);
            println!("{}", p.display());
            Ok(())
        }
    }
}

/// `dn`'s command line, with the add-ons of this build. The open-source `dn` passes none.
/// `dn node run` loads them (`node::Node::start_with_addons`).
pub async fn main_with_addons(addons: Vec<Arc<dyn dn_plugin_api::Plugin>>) -> ExitCode {
    // Warnings only by default, so `dn`'s own output stays as it was; `RUST_LOG=info` adds
    // one line per model run (ADR-0020 §8). Written to stderr, never sent anywhere.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
    let cli = Cli::parse();
    let r = match cli.cmd {
        Cmd::Run(a) => run(a).await,
        Cmd::Fit(a) => fit_cmd(a).await,
        Cmd::Bench(a) => bench::run(a).await,
        Cmd::BenchReport(a) => report::run(a),
        Cmd::BenchEmbed(a) => embed_eval::run(a).await,
        Cmd::BenchSearch(a) => search_eval::run(a).await,
        Cmd::SetupEval(a) => setup_eval::run(a).await,
        Cmd::Eval(a) => eval::run(a).await,
        Cmd::Models { cmd } => models_cmd(cmd).await,
        #[cfg(feature = "commercial")]
        Cmd::Node { cmd } => node::command(cmd, addons).await,
    };
    // Only `dn node` loads add-ons; a build without it has nothing to load them into.
    #[cfg(not(feature = "commercial"))]
    drop(addons);
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dn: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Model output for a terminal: every control character but newline and tab is spelled out
/// (`<U+001B>`), so escape sequences (CSI, OSC 8 links, a bare ESC) are shown, not obeyed.
fn printable(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() && c != '\n' && c != '\t' {
            let _ = write!(out, "<U+{:04X}>", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn terminal_escapes_in_model_output_are_spelled_out() {
        let csi = super::printable("a\u{1b}[2Jb");
        assert_eq!(csi, "a<U+001B>[2Jb");
        let osc = super::printable("\u{1b}]8;;http://x\u{7}link\u{1b}]8;;\u{7}");
        assert!(!osc.contains('\u{1b}') && !osc.contains('\u{7}'), "{osc}");
        assert!(osc.contains("<U+001B>]8;;http://x<U+0007>link"), "{osc}");
        assert_eq!(super::printable("\u{1b}"), "<U+001B>");
        assert_eq!(super::printable("\u{9b}31m"), "<U+009B>31m");
        assert_eq!(super::printable("a\tb\nc ü"), "a\tb\nc ü");
    }

    use super::*;

    /// A model on Almend's list of blocked models is refused however it is named, so the
    /// command line and the Node (which load through `resolve_model`) never run it (#1248).
    #[test]
    fn a_blocked_model_is_refused_by_path_and_by_catalogue_id() {
        let entry = Catalog::builtin().models[0].clone();
        let dir = std::env::temp_dir().join(format!("dn-resolve-{}", std::process::id()));
        let hub = dir.join("hf/Evil--Model-GGUF");
        std::fs::create_dir_all(&hub).unwrap();
        let file = hub.join("x.gguf");
        std::fs::write(&file, b"weights").unwrap();
        let list = |repo: &str| {
            dn_tools::blocked_models::Status::Active(
                dn_models::denylist::parse(
                    format!(
                        r#"{{"format":1,"serial":1,"issued":"2026-12-20","entries":[{{"repo":"{repo}","reason":"Known bad.","listed":"2026-12-01"}}]}}"#
                    )
                    .as_bytes(),
                )
                .unwrap(),
            )
        };
        let path = file.display().to_string();
        assert!(
            resolve_model_with(&path, &list("Evil/Model-GGUF"))
                .is_err_and(|e| e.contains("Known bad"))
        );
        assert!(resolve_model_with(&path, &list("Other/Repo")).is_ok());
        assert!(
            resolve_model_with(&entry.id, &list(&entry.repo))
                .is_err_and(|e| e.contains("Known bad"))
        );
        assert!(resolve_model_with(&path, &dn_tools::blocked_models::Status::NoKey).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn moe() -> ModelFootprint {
        ModelFootprint {
            weight_bytes: 18_600_000_000,
            expert_bytes: 17_500_000_000,
            expert_count: 0,
            expert_used: 0,
            n_params: 30_500_000_000,
            n_layer: 48,
            n_ctx_train: 40_960,
            n_vocab: 151_936,
            n_embd: 2048,
            kv_elems_per_token: 48 * 4 * (128 + 128),
            quant: Some("Q4_K_M".into()),
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            embedding: false,
        }
    }

    fn mach() -> Machine {
        Machine::discrete(32 * GIB, 8 * GIB)
    }

    #[test]
    fn fit_fills_unset_load_options() {
        let a = LoadArgs::default();
        let (o, est) = a.plan("m", &moe(), &mach()).unwrap();
        let rec = dn_models::fit(&moe(), &mach()).recommended;
        assert_eq!(est, rec);
        assert_eq!(o.n_ctx, Some(rec.n_ctx));
        assert_eq!(o.gpu_layers, rec.placement.gpu_layers);
        assert!(rec.placement.moe_cpu_layers > 0);
        assert_eq!(
            o.moe_offload,
            MoeOffload::FirstLayers(rec.placement.moe_cpu_layers)
        );
    }

    #[test]
    fn user_settings_win_over_fit() {
        let a = LoadArgs {
            ctx: Some(1024),
            gpu_layers: Some(3),
            moe_cpu: Some("all".into()),
            kv: Some(KvArg::Q4_0),
            ..Default::default()
        };
        let (o, _) = a.plan("m", &moe(), &mach()).unwrap();
        assert_eq!(o.n_ctx, Some(1024));
        assert_eq!(o.gpu_layers, Some(3));
        assert_eq!(o.moe_offload, MoeOffload::All);
        assert_eq!(o.kv_cache, KvCacheQuant::Q4_0);
    }

    #[test]
    fn the_estimate_counts_the_prompt_cache_the_user_chose() {
        let at = |a: LoadArgs| a.plan("m", &moe(), &mach()).unwrap().1.prompt_cache_bytes;
        assert_eq!(at(LoadArgs::default()), mach().prompt_cache_bytes());
        let off = LoadArgs {
            no_prompt_cache: true,
            ..Default::default()
        };
        assert_eq!(at(off), 0);
        let mib = LoadArgs {
            prompt_cache_mib: Some(300),
            ..Default::default()
        };
        assert_eq!(at(mib), 300 << 20);
    }

    #[test]
    fn an_embedding_model_loads_without_a_prompt_cache() {
        let embed = ModelFootprint {
            embedding: true,
            ..moe()
        };
        let mib = LoadArgs {
            prompt_cache_mib: Some(300),
            ..Default::default()
        };
        for a in [LoadArgs::default(), mib] {
            let (o, est) = a.plan("m", &embed, &mach()).unwrap();
            assert_eq!(o.prompt_cache, PromptCache::off());
            assert_eq!(est.prompt_cache_bytes, 0);
        }
    }

    #[test]
    fn placement_reestimated_for_user_ctx() {
        // Bigger context → more KV → at least as many expert layers pushed to RAM.
        let small = LoadArgs::default().with_ctx(2048);
        let big = LoadArgs::default().with_ctx(32768);
        let (os, es) = small.plan("m", &moe(), &mach()).unwrap();
        let (ob, eb) = big.plan("m", &moe(), &mach()).unwrap();
        assert_eq!((es.n_ctx, eb.n_ctx), (2048, 32768));
        assert_eq!((os.n_ctx, ob.n_ctx), (Some(2048), Some(32768)));
        assert!(eb.kv_bytes > es.kv_bytes);
        assert!(eb.placement.moe_cpu_layers >= es.placement.moe_cpu_layers);
        assert_eq!(eb, dn_models::fit::estimate(&moe(), &mach(), 32768, eb.kv));
    }

    #[test]
    fn refuses_what_wont_fit_unless_forced() {
        let tiny = Machine::cpu_only(4 * GIB);
        let e = LoadArgs::default()
            .plan("big.gguf", &moe(), &tiny)
            .unwrap_err();
        assert!(e.contains("won't fit") && e.contains("--force"), "{e}");
        let forced = LoadArgs {
            force: true,
            ..Default::default()
        };
        let (_, est) = forced.plan("big.gguf", &moe(), &tiny).unwrap();
        assert_eq!(est.status, FitStatus::MemoryBlocked);
    }

    #[test]
    fn the_model_check_refuses_blocked_models_and_needs_the_exact_template() {
        use dn_models::check::{CheckCache, TemplateAcceptances};
        use dn_models::gguf::write::{V, gguf};
        let dir = std::env::temp_dir().join(format!("dn-cli-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cache = CheckCache::open(None);
        let kept = TemplateAcceptances::open(Some(dir.join(".accepted-templates.json")));
        let check = |m: &std::path::Path, a: &Accept| {
            check_model_with(m, a, &cache, &kept, Default::default())
        };
        let none = Accept::default();
        let warnings = Accept {
            warnings: true,
            templates: vec![],
        };
        let good = gguf(
            &[("general.architecture", V::Str("llama"))],
            &[("a.weight", &[8], 0, 32)],
        );
        let m = dir.join("m.gguf");
        std::fs::write(&m, &good).unwrap();
        assert!(check(&m, &none).is_ok());
        // A clean template nothing can verify: refused, also with --accept-model-warnings,
        // and the refusal prints its hash.
        let t = "{{ messages[1].content }}";
        std::fs::write(dn_models::template::sidecar_path(&m), t).unwrap();
        let sha = hex256(t.as_bytes());
        for a in [&none, &warnings] {
            let Err(e) = check(&m, a) else { panic!() };
            assert!(e.contains(&format!("--accept-template {sha}")), "{e}");
            assert!(!e.contains("--accept-model-warnings"), "{e}");
        }
        // Another hash doesn't do.
        let other = Accept {
            warnings: false,
            templates: vec![hex256(b"other")],
        };
        assert!(check(&m, &other).is_err());
        // The exact hash: loads, and is remembered for the file.
        let exact = Accept {
            warnings: false,
            templates: vec![sha.clone()],
        };
        assert!(check(&m, &exact).is_ok());
        assert!(check(&m, &none).is_ok());
        // Another template on the same file is refused again, also when it's the same size
        // (its content is part of the check key, #612).
        let t2 = "{{ messages[0].content }}";
        std::fs::write(dn_models::template::sidecar_path(&m), t2).unwrap();
        let Err(e) = check(&m, &none) else { panic!() };
        assert!(e.contains(&hex256(t2.as_bytes())), "{e}");
        // So is a changed file with the accepted template.
        std::fs::write(dn_models::template::sidecar_path(&m), t).unwrap();
        assert!(check(&m, &none).is_ok());
        let mut grown = good.clone();
        grown.extend([0u8; 32]);
        std::fs::write(&m, &grown).unwrap();
        assert!(check(&m, &none).is_err());
        // Blocked: bytes after the data, refused whatever is accepted.
        let mut bad = good.clone();
        bad.extend(b"MZ payload");
        let b = dir.join("b.gguf");
        std::fs::write(&b, bad).unwrap();
        let all = Accept {
            warnings: true,
            templates: vec![sha.clone()],
        };
        let Err(e) = check(&b, &all) else { panic!() };
        assert!(e.contains("can't be overridden"), "{e}");
        // Unverified, with something the scan finds: Blocked too, even with its hash.
        std::fs::write(&m, &good).unwrap();
        let u = "{{ 'see https://x' }}";
        std::fs::write(dn_models::template::sidecar_path(&m), u).unwrap();
        let all = Accept {
            warnings: true,
            templates: vec![hex256(u.as_bytes())],
        };
        let Err(e) = check(&m, &all) else { panic!() };
        assert!(e.contains("can't be overridden"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn hex256(b: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }

    #[test]
    fn accept_template_takes_only_a_sha256() {
        let sha = "AB".repeat(32);
        assert_eq!(parse_sha256(&sha).unwrap(), "ab".repeat(32));
        assert!(parse_sha256("abc").is_err());
        assert!(parse_sha256(&"g".repeat(64)).is_err());
    }

    #[test]
    fn no_auto_keeps_llama_defaults() {
        let a = LoadArgs {
            no_auto: true,
            ..Default::default()
        };
        // auto_options returns before touching the file.
        let (o, est) = a
            .auto_options(std::path::Path::new("/nonexistent.gguf"))
            .unwrap();
        assert!(est.is_none());
        // Prompt reuse isn't a llama.cpp setting: it keeps this machine's default.
        assert_eq!(
            o,
            LoadOptions {
                prompt_cache: PromptCache::for_ram(dn_models::total_ram()),
                ..LoadOptions::default()
            }
        );
    }

    #[test]
    fn bench_context_sized_to_the_run() {
        assert_eq!(bench::bench_ctx(None, 512, 128), 512 + 128 + 128 + 64);
        assert_eq!(bench::bench_ctx(Some(4096), 512, 128), 4096);
        assert_eq!(bench::bench_ctx(Some(100), 512, 128), 512 + 128 + 128 + 64);
    }
}

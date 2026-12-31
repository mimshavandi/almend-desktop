//! Curated model catalogue (`catalog.json`, compiled in). URLs are pinned to a Hugging Face
//! commit, and every file has its size and SHA-256 so downloads are verified.

use dn_core::model::Capability;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub repo: String,
    /// The Hub repo this file was made from (the original weights), as curated here. It's
    /// what an adapter must have been trained on (#589). `None` for models adapters
    /// don't apply to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Hugging Face commit the file is pinned to.
    pub revision: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub quant: String,
    pub params_b: f64,
    pub capabilities: Vec<Capability>,
    /// Licence id from the model card (users accept it by downloading).
    pub license: String,
    #[serde(default)]
    pub notes: String,
    /// Chat models: whether the chat template handles tool calls, as read from the GGUF header
    /// (T-INF-26; checked by `every_chat_model_has_a_chat_template`). `None` for embedding
    /// models and models outside the catalogue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_support: Option<crate::kind::ToolSupport>,
    /// One of the models we recommend (#219): shown with a "Recommended" chip in the model
    /// list and in Hugging Face search results for its repo, on the machines
    /// [`Catalog::recommended_for`] picks it for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<Recommendation>,
    /// The context and KV cache to load this model with on a machine where they fit
    /// ([`crate::fit::pinned`]), instead of llama.cpp's default (#586). `None`: the fit
    /// estimator decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<LoadPin>,
    /// SHA-256 of the chat template in the pinned file, the original the model check
    /// compares other copies of this model with (#421). Only the hash is kept here; the
    /// template itself is the model publisher's, read from the file when it's needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_sha256: Option<String>,
    /// Fingerprint of the pinned file's tokenizer ([`crate::gguf::Layout::tokenizer_sha256`]).
    /// A file from this model's repo with another tokenizer is Blocked (#421).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer_sha256: Option<String>,
    /// How much of its context the model was measured to use well (#350, `dn eval context`:
    /// retrieval at at least 0.85 at every tested length). The chat input budget uses up to
    /// this much of the loaded context instead of the 60% default; `None`: not measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_context: Option<EffectiveContext>,
    /// The publisher's sampling settings, from its `generation_config.json` or model card
    /// (#1364). Used when a request sets no temperature. `None`: the publisher gives none,
    /// or the model doesn't sample (embedding); the general settings apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<ModelSampling>,
}

/// One set of sampling settings. A filter left out isn't applied.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sampling {
    pub temperature: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    /// Taken off the score of a token already written in this answer, once per token (#1956).
    /// Only where an evaluation showed it helps; left out: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
}

/// A model's sampling, and another set while it thinks when its publisher gives one (Qwen3).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSampling {
    pub default: Sampling,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Sampling>,
}

/// A measured effective context, with where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveContext {
    pub tokens: u32,
    /// When it was measured (YYYY-MM-DD).
    pub measured: String,
    pub source: String,
}

/// Load settings a catalogue entry pins (`{"n_ctx": 32768, "kv": "q8_0"}`). A key it
/// doesn't know fails the catalogue, so a misspelt one can't silently drop a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadPin {
    pub n_ctx: u32,
    pub kv: crate::fit::KvType,
    /// The most RAM, in MiB, the prompt cache may keep for other chats while this pin
    /// applies (lower than the machine's default, to keep headroom). `None`: the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_mib: Option<u32>,
}

/// For which machines a catalogue model is recommended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Recommendation {
    /// `true`: on every machine (the search model). `false` is the same as no flag.
    Always(bool),
    /// `{"memory_gb": 8}`: on machines with at least this much memory, unless a pick for a
    /// bigger tier applies too (one chat pick per memory size).
    ForMemory { memory_gb: u32 },
}

impl CatalogEntry {
    /// `file` is a plain file name (no `/`, `\\`, `..` or drive prefix), so a pull can't
    /// write outside the models directory.
    pub fn has_plain_file_name(&self) -> bool {
        let f = &self.file;
        !f.is_empty() && !f.contains(['/', '\\', ':']) && f != "." && !f.contains("..")
    }

    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub models: Vec<CatalogEntry>,
}

impl Catalog {
    /// The built-in catalogue.
    pub fn builtin() -> Self {
        serde_json::from_str(include_str!("../catalog.json")).expect("catalog.json is valid")
    }

    pub fn get(&self, id: &str) -> Option<&CatalogEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    /// The entries recommended on a machine with `total_ram` bytes of memory: every
    /// `Always` pick, and the memory pick for the largest tier the machine reaches. Memory is
    /// rounded to whole GiB first, so an "8 GB" machine that reports a little less (memory the
    /// firmware keeps) still counts as 8 GB. Below the smallest tier there is no memory pick.
    pub fn recommended_for(&self, total_ram: u64) -> Vec<&CatalogEntry> {
        let gb = (total_ram + crate::fit::GIB / 2) / crate::fit::GIB;
        let tier = self
            .models
            .iter()
            .filter_map(|m| match m.recommended {
                Some(Recommendation::ForMemory { memory_gb }) if u64::from(memory_gb) <= gb => {
                    Some(memory_gb)
                }
                _ => None,
            })
            .max();
        self.models
            .iter()
            .filter(|m| match m.recommended {
                Some(Recommendation::Always(on)) => on,
                Some(Recommendation::ForMemory { memory_gb }) => Some(memory_gb) == tier,
                None => false,
            })
            .collect()
    }

    /// Whether an entry recommended on this machine (see [`Self::recommended_for`]) comes
    /// from Hugging Face repo `repo` (any file when `file` is `None`). Repo ids compare
    /// without case, as the Hub does.
    pub fn recommends(&self, repo: &str, file: Option<&str>, total_ram: u64) -> bool {
        self.recommended_for(total_ram)
            .iter()
            .any(|m| m.repo.eq_ignore_ascii_case(repo) && file.is_none_or(|f| f == m.file))
    }
}

#[cfg(test)]
mod tests {

    /// #350: the four measured models get their full trained
    /// window, with the measurement's source; nothing else is measured.
    #[test]
    fn the_measured_effective_contexts_are_the_four_trained_windows() {
        let c = Catalog::builtin();
        let measured: Vec<(&str, u32)> = c
            .models
            .iter()
            .filter_map(|m| {
                m.effective_context
                    .as_ref()
                    .map(|e| (m.id.as_str(), e.tokens))
            })
            .collect();
        assert_eq!(
            measured,
            [
                ("llama-3.2-3b-instruct-q4_k_m", 131_072),
                ("llama-3.1-8b-instruct-q4_k_m", 131_072),
                ("qwen3-8b-q4_k_m", 40_960),
                ("mistral-small-24b-instruct-2501-q4_k_m", 32_768),
            ]
        );
        for m in &c.models {
            if let Some(e) = &m.effective_context {
                assert!(e.source.contains("#350"), "{}", m.id);
                assert_eq!(e.measured.len(), 10, "{}", m.id);
            }
        }
    }
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_model_has_its_check_references() {
        let hex = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
        for m in Catalog::builtin().models {
            assert!(
                m.tokenizer_sha256.as_deref().is_some_and(hex),
                "{}: tokenizer_sha256 (run print_check_references)",
                m.id
            );
            if m.capabilities.contains(&Capability::Chat) {
                assert!(
                    m.template_sha256.as_deref().is_some_and(hex),
                    "{}: template_sha256 (run print_check_references)",
                    m.id
                );
            }
        }
    }

    #[test]
    fn builtin_catalog_is_well_formed() {
        let c = Catalog::builtin();
        assert!(c.models.len() >= 10);
        let mut ids = HashSet::new();
        for m in &c.models {
            // Chat models say whether they make tool calls (T-INF-26); others don't.
            assert_eq!(
                m.tool_support.is_some(),
                m.capabilities.contains(&Capability::Chat),
                "{}",
                m.id
            );
            assert!(ids.insert(&m.id), "duplicate id {}", m.id);
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{}", m.id);
            assert_eq!(m.revision.len(), 40, "{}", m.id);
            assert!(m.file.ends_with(".gguf"), "{}", m.id);
            assert!(m.has_plain_file_name(), "{}", m.id);
            // The smallest entry is an 84 MB embedding model.
            assert!(m.size > 50_000_000, "{}", m.id);
            assert!(!m.capabilities.is_empty(), "{}", m.id);
        }
        assert!(c.get("qwen2.5-0.5b-instruct-q4_k_m").is_some());
        assert!(
            c.models
                .iter()
                .any(|m| m.capabilities.contains(&Capability::Embedding))
        );
    }

    #[test]
    fn nomic_embed_v15_is_a_tiny_embedding_model() {
        let c = Catalog::builtin();
        let m = c
            .get("nomic-embed-text-v1.5-q4_k_m")
            .expect("in the catalogue");
        // Never a chat model: the resolver and the slot pickers match on capabilities.
        assert_eq!(m.capabilities, [Capability::Embedding]);
        assert_eq!(m.license, "apache-2.0");
        assert_eq!(
            m.url(),
            "https://huggingface.co/nomic-ai/nomic-embed-text-v1.5-GGUF/resolve/0188c9bf409793f810680a5a431e7b899c46104c/nomic-embed-text-v1.5.Q4_K_M.gguf"
        );
        // Ready with lots of headroom on the smallest machine we target.
        let fp = crate::ModelFootprint {
            weight_bytes: m.size,
            expert_bytes: 0,
            expert_count: 0,
            expert_used: 0,
            n_params: (m.params_b * 1e9) as u64,
            n_layer: 12,
            n_ctx_train: 2048,
            n_vocab: 30_522,
            n_embd: 768,
            kv_elems_per_token: 12 * 12 * 128,
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            quant: Some(m.quant.clone()),
            embedding: false,
        };
        let r = crate::fit(&fp, &crate::Machine::unified(8 * crate::fit::GIB));
        assert_eq!(r.status, dn_core::model::FitStatus::Ready);
        assert!(r.recommended.need_bytes < crate::fit::GIB);
        // Its 2048-token training context is not a reason to suggest a smaller quant.
        assert_eq!(r.suggested_quant, None);
    }

    /// Every chat model in the catalogue carries its own chat template in the GGUF, so it
    /// renders with its own template (T-INF-23). Reads each file's header from the Hub with
    /// range requests (a few MB per model).
    /// The model check's references (#421): each pinned file's chat template and tokenizer
    /// fingerprint, read from its header on the Hub. Prints them as JSON, and with
    /// `DN_TEMPLATES_OUT=<dir>` saves each template as `<sha256>.jinja`.
    #[tokio::test]
    #[ignore = "network: reads GGUF headers from huggingface.co"]
    async fn print_check_references() {
        use sha2::{Digest, Sha256};
        let hub = crate::hub::HubClient::new(crate::hub::HubConfig::from_env()).unwrap();
        for m in Catalog::builtin().models {
            let file = crate::hub::RepoFile {
                path: m.file.clone(),
                size: m.size,
                sha256: Some(m.sha256.clone()),
            };
            let g = hub.gguf_header(&m.repo, &m.revision, &file).await.unwrap();
            let tpl = g.chat_template().map(|t| {
                let h: String = Sha256::digest(t.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if let Some(dir) = std::env::var_os("DN_TEMPLATES_OUT") {
                    std::fs::write(std::path::Path::new(&dir).join(format!("{h}.jinja")), t)
                        .unwrap();
                }
                h
            });
            println!(
                "{}",
                serde_json::json!({
                    "id": m.id,
                    "template_sha256": tpl,
                    "tokenizer_sha256": g.layout.tokenizer_sha256,
                })
            );
        }
    }

    #[tokio::test]
    #[ignore = "network: reads GGUF headers from huggingface.co"]
    async fn every_chat_model_has_a_chat_template() {
        let hub = crate::hub::HubClient::new(crate::hub::HubConfig::from_env()).unwrap();
        let mut missing = vec![];
        for m in Catalog::builtin().models {
            if !m.capabilities.contains(&Capability::Chat) {
                continue;
            }
            let file = crate::hub::RepoFile {
                path: m.file.clone(),
                size: m.size,
                sha256: Some(m.sha256.clone()),
            };
            let g = hub.gguf_header(&m.repo, &m.revision, &file).await.unwrap();
            // The catalogue's tool_support is what the header says (T-INF-26).
            let traits = crate::kind::from_gguf(&g);
            assert_eq!(
                Some(traits.tool_support),
                m.tool_support,
                "{}: catalogue tool_support differs from the header",
                m.id
            );
            match g.chat_template() {
                Some(t) => {
                    eprintln!("ok  {} ({} bytes)", m.id, t.len());
                    // DN_TEMPLATES_OUT=<dir> saves them, for dn-inference's
                    // `real_templates_render` test (DN_TEST_TEMPLATES).
                    if let Some(dir) = std::env::var_os("DN_TEMPLATES_OUT") {
                        let p = std::path::Path::new(&dir).join(format!("{}.jinja", m.id));
                        std::fs::write(p, t).unwrap();
                    }
                }
                None => missing.push(m.id),
            }
        }
        assert!(missing.is_empty(), "no chat template in: {missing:?}");
    }

    /// The recommended models (#219): the search model on every machine, and the chat
    /// default the notes already name for 8 GB and 16 GB machines. The chip comes from this
    /// data, not from the UI.
    #[test]
    fn a_misspelt_load_pin_key_fails_instead_of_dropping_the_setting() {
        let ok: LoadPin =
            serde_json::from_str(r#"{"n_ctx": 32768, "kv": "q8_0", "prompt_cache_mib": 1024}"#)
                .unwrap();
        assert_eq!(ok.prompt_cache_mib, Some(1024));
        assert!(
            serde_json::from_str::<LoadPin>(
                r#"{"n_ctx": 32768, "kv": "q8_0", "prompt_cache_mb": 1024}"#
            )
            .is_err()
        );
    }

    /// Every pinned context is no longer than its file was trained for. Reads the pinned
    /// files from the Hugging Face cache (`HF_HUB_CACHE`, else `~/.cache/huggingface/hub`),
    /// so it's ignored where they aren't downloaded:
    ///
    /// ```sh
    /// cargo test -p dn-models -- --ignored pinned_contexts_are_within_the_trained_context
    /// ```
    #[test]
    #[ignore = "needs the pinned files in the Hugging Face cache"]
    fn pinned_contexts_are_within_the_trained_context() {
        let hub = std::env::var_os("HF_HUB_CACHE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(std::env::var_os("HOME").unwrap())
                    .join(".cache/huggingface/hub")
            });
        let c = Catalog::builtin();
        let pinned: Vec<&CatalogEntry> = c.models.iter().filter(|m| m.load.is_some()).collect();
        assert!(!pinned.is_empty());
        for m in pinned {
            let path = hub
                .join(format!("models--{}", m.repo.replace('/', "--")))
                .join("snapshots")
                .join(&m.revision)
                .join(&m.file);
            let g = crate::Gguf::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let trained = crate::fit::ModelFootprint::from_gguf(&g).n_ctx_train;
            let pin = m.load.unwrap();
            assert!(
                pin.n_ctx <= trained,
                "{}: pinned {} > trained {trained}",
                m.id,
                pin.n_ctx
            );
        }
    }

    #[test]
    fn the_recommended_models_follow_the_machine_memory() {
        let c = Catalog::builtin();
        let gb = |n: u64| n * crate::fit::GIB;
        let ids = |ram: u64| -> Vec<&str> {
            c.recommended_for(ram)
                .iter()
                .map(|m| m.id.as_str())
                .collect()
        };
        let search = "nomic-embed-text-v2-moe-q5_k_m";
        // Below 8 GB: the search model only, no chat pick.
        assert_eq!(ids(gb(4)), [search]);
        // 8 GB (also as reported with some memory kept by the firmware), and up to 15 GB.
        let eight = ["llama-3.2-3b-instruct-q4_k_m", search];
        assert_eq!(ids(gb(8)), eight);
        assert_eq!(ids(gb(8) - gb(1) / 4), eight);
        assert_eq!(ids(gb(12)), eight);
        // 16 GB up to 31 GB: the 16 GB pick only, never two chat picks.
        assert_eq!(ids(gb(16)), ["qwen3-8b-q4_k_m", search]);
        assert_eq!(ids(gb(24)), ["qwen3-8b-q4_k_m", search]);
        // 32 GB and more: the 32 GB pick (#586), pinned at 32k with a q8_0 KV cache.
        let big = ["qwen3-30b-a3b-iq4_xs", search];
        assert_eq!(ids(gb(32)), big);
        assert_eq!(ids(gb(32) - gb(1) / 4), big);
        assert_eq!(ids(gb(64)), big);
        assert_eq!(
            c.get("qwen3-30b-a3b-iq4_xs").unwrap().load,
            Some(LoadPin {
                n_ctx: 32768,
                kv: crate::fit::KvType::Q8_0,
                prompt_cache_mib: Some(1024),
            })
        );
        // Each memory pick is the model its notes call the default for that size.
        for m in &c.models {
            if let Some(Recommendation::ForMemory { memory_gb }) = m.recommended {
                assert!(m.capabilities.contains(&Capability::Chat), "{}", m.id);
                assert!(m.notes.contains(&format!("{memory_gb} GB")), "{}", m.id);
            }
        }

        assert!(c.recommends("nomic-ai/nomic-embed-text-v2-moe-GGUF", None, gb(4)));
        assert!(c.recommends(
            "NOMIC-AI/nomic-embed-text-v2-moe-gguf",
            Some("nomic-embed-text-v2-moe.Q5_K_M.gguf"),
            gb(4)
        ));
        // The same repo's other file isn't the recommended one.
        assert!(!c.recommends(
            "nomic-ai/nomic-embed-text-v2-moe-GGUF",
            Some("nomic-embed-text-v2-moe.Q8_0.gguf"),
            gb(4)
        ));
        assert!(c.recommends("Qwen/Qwen3-8B-GGUF", None, gb(16)));
        assert!(!c.recommends("Qwen/Qwen3-8B-GGUF", None, gb(8)));
        assert!(!c.recommends("Qwen/Qwen2.5-0.5B-Instruct-GGUF", None, gb(16)));
    }

    #[test]
    fn path_like_file_names_rejected() {
        let mut m = Catalog::builtin().models[0].clone();
        for bad in ["../x.gguf", "a/b.gguf", "a\\b.gguf", "C:x.gguf", "..", ""] {
            m.file = bad.into();
            assert!(!m.has_plain_file_name(), "{bad}");
        }
    }

    #[test]
    fn url_is_pinned() {
        let c = Catalog::builtin();
        let m = c.get("qwen2.5-0.5b-instruct-q4_k_m").unwrap();
        assert_eq!(
            m.url(),
            "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf"
        );
    }

    #[test]
    fn every_chat_model_has_its_publishers_sampling_unless_the_publisher_gives_none() {
        // Phi-4 mini: Microsoft's card and generation_config give no sampling settings (its
        // code examples use temperature 0), so it keeps the general ones (#1364). Llama 3.2 3B:
        // Meta's 0.6 / 0.9 made fewer artifacts than the general settings, so it keeps those.
        const NONE_GIVEN: &[&str] = &["phi-4-mini-instruct-q4_k_m", "llama-3.2-3b-instruct-q4_k_m"];
        for e in &Catalog::builtin().models {
            let chat = !e.capabilities.contains(&Capability::Embedding);
            assert_eq!(
                e.sampling.is_some(),
                chat && !NONE_GIVEN.contains(&e.id.as_str()),
                "{}",
                e.id
            );
        }
    }

    #[test]
    fn a_presence_penalty_is_in_range_and_left_out_means_off() {
        let s: Sampling = serde_json::from_str(r#"{"temperature": 0.7}"#).unwrap();
        assert_eq!(s.presence_penalty, None);
        let s: Sampling =
            serde_json::from_str(r#"{"temperature": 0.7, "presence_penalty": 0.5}"#).unwrap();
        assert_eq!(s.presence_penalty, Some(0.5));
        assert!(
            !serde_json::to_string(&Sampling {
                presence_penalty: None,
                ..s
            })
            .unwrap()
            .contains("presence"),
            "none isn't written"
        );
        // What the engine accepts: -2 to 2.
        for e in &Catalog::builtin().models {
            for set in e
                .sampling
                .iter()
                .flat_map(|m| [Some(m.default), m.thinking])
            {
                if let Some(p) = set.and_then(|s| s.presence_penalty) {
                    assert!((-2.0..=2.0).contains(&p), "{}: {p}", e.id);
                }
            }
        }
    }
}

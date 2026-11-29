//! Chat templates published by a model's own publisher, at a pinned revision
//! (`official_templates.json`, #421, #461).
//!
//! A GGUF whose template is an exact copy of one of these is Checked, with the note
//! "official template, reviewed". Scan findings in it are shown as notes, because vendors'
//! own templates do say things like "do not tell the user about function calls". Any other
//! template goes through the usual rules.
//!
//! Entries are added only by a PR that quotes each template's text for review. Only hashes
//! are kept here: the templates are their publishers' text, under their own licences.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// One reviewed official template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialTemplate {
    pub template_sha256: String,
    /// The publisher's repo and the commit the template was read at.
    pub repo: String,
    pub revision: String,
    /// The file it came from (`tokenizer_config.json`, `chat_template.jinja` or a GGUF).
    pub file: String,
    /// The publisher's licence id.
    pub license: String,
    /// Other repos of the same publisher with this exact template.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_in: Vec<String>,
    /// Who reviewed it, and when.
    pub reviewed: String,
}

#[derive(Deserialize)]
struct File {
    version: u32,
    templates: Vec<OfficialTemplate>,
}

/// The reviewed official templates, compiled in.
pub fn official_templates() -> &'static [OfficialTemplate] {
    static LIST: OnceLock<Vec<OfficialTemplate>> = OnceLock::new();
    LIST.get_or_init(|| {
        let f: File = serde_json::from_str(include_str!("../official_templates.json"))
            .expect("official_templates.json is valid");
        assert_eq!(f.version, 1, "official_templates.json version");
        f.templates
    })
}

/// The official template with this SHA-256, if there is one.
pub fn official(sha256: &str) -> Option<&'static OfficialTemplate> {
    official_templates()
        .iter()
        .find(|t| t.template_sha256 == sha256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_entry_is_complete_and_listed_once() {
        let hex = |s: &str, n: usize| s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit());
        let mut seen = HashSet::new();
        for t in official_templates() {
            assert!(hex(&t.template_sha256, 64), "{t:?}");
            assert!(hex(&t.revision, 40), "{t:?}: a pinned commit");
            assert!(crate::hub::validate_repo_id(&t.repo).is_ok(), "{t:?}");
            assert!(!t.file.is_empty() && !t.license.is_empty() && !t.reviewed.is_empty());
            assert!(
                seen.insert(&t.template_sha256),
                "listed twice: {}",
                t.template_sha256
            );
        }
        assert!(official("0".repeat(64).as_str()).is_none());
    }

    /// The families the lead asked for first, for those that can be read without an account
    /// (Llama and Gemma are gated; see #461).
    #[test]
    fn the_first_families_are_there() {
        for publisher in ["Qwen/", "mistralai/", "microsoft/", "nvidia/"] {
            assert!(
                official_templates()
                    .iter()
                    .any(|t| t.repo.starts_with(publisher)),
                "{publisher}"
            );
        }
    }
}

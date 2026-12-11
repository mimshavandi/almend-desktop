//! Speech-to-text models for dictation (ADR-0026 §2.1, §2.4): Whisper in ggml format and the
//! Silero voice detector, from `speech.json` (compiled in). Like the chat catalogue, every file
//! is pinned to a Hugging Face commit with its size and SHA-256, and nothing downloads without
//! the person's click. Kept apart from `catalog.json` because these aren't GGUF files: the
//! GGUF checks, fit estimator and chat pickers don't apply to them.

use crate::download::{DownloadError, Expected, Progress, download_to};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The folder under the models directory that speech files go in.
pub const DIR: &str = "speech";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechEntry {
    pub id: String,
    pub name: String,
    pub repo: String,
    /// Hugging Face commit the file is pinned to.
    pub revision: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// Licence id from the model card, shown before download.
    pub license: String,
    /// Memory the model needs while it runs, from whisper.cpp's own figures.
    pub memory_mb: u32,
    /// The smallest machine (GB of memory) this model is the recommended pick for.
    pub recommended_gb: Option<u32>,
}

impl SpeechEntry {
    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }

    /// Where the file lives once downloaded: `<models dir>/speech/<file>`.
    pub fn path(&self, models_dir: &Path) -> PathBuf {
        models_dir.join(DIR).join(&self.file)
    }

    fn has_plain_file_name(&self) -> bool {
        let f = &self.file;
        !f.is_empty() && !f.contains(['/', '\\', ':']) && f != "." && !f.contains("..")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechCatalog {
    pub version: u32,
    /// The voice detector every Whisper model runs with; downloaded with the first model.
    pub vad: SpeechEntry,
    pub models: Vec<SpeechEntry>,
}

impl SpeechCatalog {
    pub fn builtin() -> Self {
        serde_json::from_str(include_str!("../speech.json")).expect("speech.json is valid")
    }

    pub fn get(&self, id: &str) -> Option<&SpeechEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    /// The recommended model on a machine with `total_ram` bytes: the one for the largest
    /// memory tier the machine reaches (rounded to whole GiB, as the chat catalogue does).
    /// Below the smallest tier, the smallest model.
    pub fn recommended_for(&self, total_ram: u64) -> Option<&SpeechEntry> {
        let gb = (total_ram + crate::fit::GIB / 2) / crate::fit::GIB;
        self.models
            .iter()
            .filter(|m| m.recommended_gb.is_some_and(|t| u64::from(t) <= gb))
            .max_by_key(|m| m.recommended_gb)
            .or_else(|| self.models.iter().min_by_key(|m| m.size))
    }
}

/// Downloads `entry` into `<models_dir>/speech/`, verifying its size and SHA-256.
pub async fn pull(
    client: &reqwest::Client,
    entry: &SpeechEntry,
    models_dir: &Path,
    progress: Progress<'_>,
) -> Result<PathBuf, DownloadError> {
    if !entry.has_plain_file_name() {
        return Err(DownloadError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("speech file name {:?} is not a plain file name", entry.file),
        )));
    }
    let url = entry.url();
    download_to(
        client,
        &Expected {
            url: &url,
            size: entry.size,
            sha256: &entry.sha256,
            bearer: None,
        },
        &entry.path(models_dir),
        progress,
    )
    .await
}

/// Whether `entry` is downloaded and verified in `models_dir`.
pub fn is_ready(entry: &SpeechEntry, models_dir: &Path) -> bool {
    crate::download::is_verified_blocking(&entry.path(models_dir), entry.size, &entry.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(c: &SpeechCatalog) -> Vec<&SpeechEntry> {
        std::iter::once(&c.vad).chain(&c.models).collect()
    }

    #[test]
    fn every_file_is_pinned_checksummed_and_licensed() {
        let c = SpeechCatalog::builtin();
        let hex = |s: &str, n: usize| s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit());
        let mut ids = std::collections::HashSet::new();
        for e in all(&c) {
            assert!(ids.insert(&e.id), "duplicate id {}", e.id);
            assert!(hex(&e.revision, 40), "{}: revision is a commit", e.id);
            assert!(hex(&e.sha256, 64), "{}: sha256", e.id);
            assert!(e.size > 0 && e.has_plain_file_name(), "{}", e.id);
            assert!(e.url().contains(&format!("/resolve/{}/", e.revision)));
            // Only formats that can't run code when loaded (ADR-0026 §2.4): ggml files.
            assert!(
                e.file.starts_with("ggml-") && e.file.ends_with(".bin"),
                "{}",
                e.id
            );
            assert_eq!(e.license, "mit", "{}", e.id);
        }
    }

    #[test]
    fn the_pick_follows_the_machine() {
        let c = SpeechCatalog::builtin();
        let gib = crate::fit::GIB;
        let pick = |gb: u64| c.recommended_for(gb * gib).unwrap().id.as_str();
        assert_eq!(pick(4), "whisper-base-q5_1");
        assert_eq!(pick(8), "whisper-base-q5_1");
        assert_eq!(pick(16), "whisper-small-q5_1");
        assert_eq!(pick(24), "whisper-small-q5_1");
        assert_eq!(pick(32), "whisper-large-v3-turbo-q5_0");
        // An "8 GB" machine that reports a little less still counts as 8 GB.
        assert_eq!(
            c.recommended_for(16 * gib - gib / 4).unwrap().id,
            "whisper-small-q5_1"
        );
    }

    #[test]
    fn files_go_under_the_speech_folder() {
        let c = SpeechCatalog::builtin();
        let p = c.models[0].path(Path::new("/m"));
        assert_eq!(p, Path::new("/m/speech/ggml-base-q5_1.bin"));
    }
}

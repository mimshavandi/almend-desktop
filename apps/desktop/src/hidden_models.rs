//! Models in the Hugging Face cache that the person chose to stop using ("Stop using in
//! Almend", ADR-0027). Their files stay where they are. The list is kept in the app's data
//! folder (`hidden-models.json`), so the scan at the next start doesn't bring them back, and
//! "Use again" removes the entry.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// One model the person stopped using, as shown where hidden models are listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenModel {
    /// Repository and file name, lower case (the key the scan uses to find the file again).
    pub key: String,
    pub name: String,
    pub repo: String,
    pub size: u64,
}

#[derive(Debug, Default)]
pub struct Hidden {
    path: Option<PathBuf>,
    items: BTreeMap<String, HiddenModel>,
}

impl Hidden {
    /// The list stored at `path`; empty when it doesn't exist. A file that can't be read is
    /// an error in the log and an empty list: a model then shows again rather than the app
    /// refusing to start.
    pub fn open(path: Option<PathBuf>) -> Self {
        let items = path
            .as_deref()
            .and_then(|p| match std::fs::read(p) {
                Ok(b) => serde_json::from_slice::<Vec<HiddenModel>>(&b)
                    .map_err(|e| tracing::warn!("hidden-models.json: {e}"))
                    .ok(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::warn!("hidden-models.json: {e}");
                    None
                }
            })
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.key.clone(), m))
            .collect();
        Self { path, items }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.items.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&HiddenModel> {
        self.items.get(key)
    }

    pub fn insert(&mut self, m: HiddenModel) -> std::io::Result<()> {
        let key = m.key.clone();
        let before = self.items.insert(key.clone(), m);
        self.write().inspect_err(|_| {
            // Not saved: not hidden either, so the screen never says more than the disk.
            match before {
                Some(b) => self.items.insert(key, b),
                None => self.items.remove(&key),
            };
        })
    }

    /// Forgets the entries whose key isn't in `found` (their model left the cache).
    pub fn retain_found(
        &mut self,
        found: &std::collections::HashSet<String>,
    ) -> std::io::Result<()> {
        let before = self.items.clone();
        self.items.retain(|k, _| found.contains(k));
        if self.items.len() == before.len() {
            return Ok(());
        }
        self.write().inspect_err(|_| self.items = before)
    }

    pub fn remove(&mut self, key: &str) -> std::io::Result<bool> {
        let Some(before) = self.items.remove(key) else {
            return Ok(false);
        };
        self.write().inspect_err(|_| {
            self.items.insert(key.to_string(), before);
        })?;
        Ok(true)
    }

    fn write(&self) -> std::io::Result<()> {
        let Some(p) = &self.path else {
            return Ok(());
        };
        let list: Vec<&HiddenModel> = self.items.values().collect();
        crate::tool_probe::write_atomic(p, &serde_json::to_vec_pretty(&list)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(key: &str) -> HiddenModel {
        HiddenModel {
            key: key.into(),
            name: "Q4".into(),
            repo: "org/m".into(),
            size: 5,
        }
    }

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dn-hidden-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("hidden-models.json")
    }

    #[test]
    fn a_hidden_model_stays_hidden_after_a_restart_until_used_again() {
        let p = file("restart");
        let mut h = Hidden::open(Some(p.clone()));
        h.insert(m("org/m|m-q4.gguf")).unwrap();
        assert!(Hidden::open(Some(p.clone())).contains("org/m|m-q4.gguf"));
        assert!(h.remove("org/m|m-q4.gguf").unwrap());
        assert!(!Hidden::open(Some(p.clone())).contains("org/m|m-q4.gguf"));
        assert!(!h.remove("org/m|m-q4.gguf").unwrap(), "already used again");
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn entries_for_models_that_left_the_cache_are_forgotten() {
        let p = file("prune");
        let mut h = Hidden::open(Some(p.clone()));
        h.insert(m("a")).unwrap();
        h.insert(m("b")).unwrap();
        h.retain_found(&["a".to_string()].into_iter().collect())
            .unwrap();
        let again = Hidden::open(Some(p.clone()));
        assert!(again.contains("a") && !again.contains("b"));
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_list_that_cant_be_saved_is_not_changed() {
        let p = file("unsaved");
        let mut h = Hidden::open(Some(p.clone()));
        // The folder's place is taken by a file, so the list can't be written.
        std::fs::create_dir_all(p.parent().unwrap().parent().unwrap()).unwrap();
        std::fs::write(p.parent().unwrap(), b"x").unwrap();
        assert!(h.insert(m("k")).is_err());
        assert!(!h.contains("k"), "not saved means not hidden");
        std::fs::remove_file(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_file_gives_an_empty_list() {
        let p = file("damaged");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{not json").unwrap();
        assert!(!Hidden::open(Some(p.clone())).contains("k"));
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
}

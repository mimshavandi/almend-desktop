// SPDX-License-Identifier: Elastic-2.0
//! The Background model of a `dn` Node: a catalogue id or a GGUF path, resolved, checked and
//! loaded with llama.cpp. The Node itself (`dn-node`) only knows [`ModelSource`]; a build that
//! loads models provides one.

use dn_core::chat::ChatModel;
use dn_core::model::ModelRef;
use dn_node::addons::{BackgroundModels, ModelSource, ReadyModel};
use dn_node::config::CheckedModel;
use dn_plugin_api::BoxFuture;
use std::sync::Arc;

use crate::{ModelLoader, PrepareError};

/// Loads the Background model with llama.cpp, checked by `dn`.
pub struct Llama<M: ModelLoader>(pub Arc<M>);

impl<M: ModelLoader> BackgroundModels for Llama<M> {
    fn source(&self, model: String, checked: Option<CheckedModel>) -> Arc<dyn ModelSource> {
        Arc::new(GgufBackground {
            model,
            checked,
            loader: self.0.clone(),
        })
    }
}

/// The Background model set in `node.json`: a catalogue id or a GGUF path, and what was
/// checked when it was set. At load the file must still have the recorded hash, and the
/// check runs again on this computer only: a Node starts unattended and never contacts the
/// Hub. Loaded with llama.cpp with the fit estimator's settings for this machine.
///
/// Remaining window: between the last identity check and llama.cpp opening the files by name,
/// and inside llama.cpp, a file can be replaced on Unix (a replacement is seen after the load
/// and the model is dropped, but it has been read by then). Windows holds the files without
/// write or delete sharing. The same holds for a single file. Someone who can write the models
/// folder can already do more.
pub struct GgufBackground {
    pub model: String,
    pub checked: Option<CheckedModel>,
    pub loader: Arc<dyn ModelLoader>,
}

impl ModelSource for GgufBackground {
    fn load(&self) -> BoxFuture<'_, Result<ReadyModel, String>> {
        Box::pin(async move {
            let id = &self.model;
            let fail = |plain: &str, detail: String| {
                eprintln!("dn node: the Background model {id}: {detail}");
                plain.to_owned()
            };
            let path = self
                .loader
                .resolve(id)
                .map_err(|e| fail("it isn't on this Node (see the Node's log)", e))?;
            let Some(rec) = &self.checked else {
                return Err(fail(
                    "it was set by an older dn and needs setting again (see the Node's log)",
                    "no record of its check: run `dn node model background` again".into(),
                ));
            };
            let changed = |p: &std::path::Path| {
                fail(
                    "the file changed since it was chosen (see the Node's log)",
                    format!(
                        "{} isn't the file that was checked. Run `dn node model background` \
                         again to check and choose it",
                        p.display()
                    ),
                )
            };
            let unreadable = |e: String| fail("it couldn't be read (see the Node's log)", e);
            // Every part of a split model is hashed and compared, so none loads unchecked. Each
            // file's identity is taken first and compared again after the model check, so a
            // file swapped while others were hashed, or before the check, is caught.
            let mut held = vec![hold(&path).map_err(unreadable)?];
            let mut ids = identities(std::slice::from_ref(&path)).map_err(unreadable)?;
            if hash_file(&path).await.map_err(unreadable)? != rec.sha256 {
                return Err(changed(&path));
            }
            let parts = part_files(&path).map_err(unreadable)?;
            if parts.len() != rec.parts_sha256.len() + 1 {
                return Err(changed(&path));
            }
            for part in &parts[1..] {
                held.push(hold(part).map_err(unreadable)?);
            }
            ids.extend(identities(&parts[1..]).map_err(unreadable)?);
            for (part, recorded) in parts.iter().skip(1).zip(&rec.parts_sha256) {
                if hash_file(part).await.map_err(unreadable)? != *recorded {
                    return Err(changed(part));
                }
            }
            let opts = self
                .loader
                .prepare_load(&path, rec.accept_warnings)
                .await
                .map_err(|e| match e {
                    PrepareError::Check(e) => {
                        fail("it didn't pass the model check (see the Node's log)", e)
                    }
                    PrepareError::Options(e) => fail(
                        "it couldn't be read, or doesn't fit in this Node's memory (see the \
                         Node's log)",
                        e,
                    ),
                    PrepareError::Confirm(e) => {
                        fail("it changed while it was checked (see the Node's log)", e)
                    }
                })?;
            // The files the check approved are the files that were hashed.
            let after = part_files(&path).map_err(unreadable)?;
            if after != parts || identities(&after).map_err(unreadable)? != ids {
                return Err(changed(&path));
            }
            let spec = dn_inference::ModelSpec::gguf(&path);
            let m = dn_inference::LoadedModel::load(
                Arc::new(dn_inference::LlamaCppBackend::new()),
                &spec,
                &opts,
            )
            .await
            .map_err(|e| fail("it couldn't be loaded (see the Node's log)", e.to_string()))?;
            // llama.cpp opened the files by name. On Unix, a file replaced meanwhile is seen
            // here and the model is dropped; on Windows `held` kept them from being replaced.
            if identities(&parts).map_err(unreadable)? != ids {
                return Err(changed(&path));
            }
            drop(held);
            eprintln!("dn node: the Background model {id} is loaded");
            Ok((
                Arc::new(m) as Arc<dyn ChatModel>,
                ModelRef::Local {
                    model_id: spec.model_id.clone(),
                },
            ))
        })
    }
}

/// SHA-256 of one file, on a blocking thread (a part can be tens of GB).
pub(crate) async fn hash_file(path: &std::path::Path) -> Result<String, String> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || dn_models::check::sha256_file(&p, |_| {}))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("couldn't read {}: {e}", path.display()))
}

/// The files of the model at `path`: itself, or every part of a split model, found from the
/// GGUF's own `split.count` and not from the file name.
pub(crate) fn part_files(path: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let parts =
        dn_models::check::model_files(path).map_err(|f| format!("{}: {}", f.reason, f.detail))?;
    // The chosen file must be the first part: llama.cpp loads from the first, and every part
    // is hashed and checked from this list.
    if parts.first().map(std::path::PathBuf::as_path) != Some(path) {
        return Err(format!(
            "{} isn't the first part of its model",
            path.display()
        ));
    }
    Ok(parts)
}

/// Opens `path` and keeps it open: on Windows without write or delete sharing, so the file
/// can't be replaced or changed until the handle is dropped (after the model is loaded). On
/// Unix nothing stops a replacement, which is seen by comparing identities after the load.
fn hold(path: &std::path::Path) -> Result<std::fs::File, String> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(1); // FILE_SHARE_READ only
    }
    o.open(path)
        .map_err(|e| format!("couldn't read {}: {e}", path.display()))
}

/// The identity (file id, size, times) of each file, to see later that none was replaced.
fn identities(files: &[std::path::PathBuf]) -> Result<Vec<dn_models::check::FileId>, String> {
    files
        .iter()
        .map(|f| {
            dn_models::check::FileId::of(f)
                .map_err(|e| format!("couldn't read {}: {e}", f.display()))
        })
        .collect()
}

/// What to record when a model is chosen: the hash of the file and of each further part.
pub(crate) async fn hash_model(path: &std::path::Path) -> Result<(String, Vec<String>), String> {
    let parts = part_files(path)?;
    let first = hash_file(path).await?;
    let mut rest = Vec::new();
    for part in parts.iter().skip(1) {
        rest.push(hash_file(part).await?);
    }
    Ok((first, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resolves a model as the path it is; these tests stop before the model check.
    struct ByPath;

    impl ModelLoader for ByPath {
        fn resolve(&self, model: &str) -> Result<std::path::PathBuf, String> {
            Ok(model.into())
        }
        fn prepare_load<'a>(
            &'a self,
            _path: &'a std::path::Path,
            _accept_warnings: bool,
        ) -> BoxFuture<'a, Result<dn_inference::LoadOptions, PrepareError>> {
            Box::pin(async { Err(PrepareError::Check("not checked in these tests".into())) })
        }
    }

    /// A GGUF header with only `split.no` and `split.count`, enough for the parts to be found.
    fn part_file(path: &std::path::Path, no: u32, count: u32, extra: &[u8]) {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        for (key, v) in [("split.no", no), ("split.count", count)] {
            b.extend((key.len() as u64).to_le_bytes());
            b.extend(key.as_bytes());
            b.extend(4u32.to_le_bytes());
            b.extend(v.to_le_bytes());
        }
        b.extend(extra);
        std::fs::write(path, b).unwrap();
    }

    /// A split model's parts are found from the file's own metadata and each is hashed, so a
    /// changed later part is caught; a file that says it is part of a split model but isn't
    /// named like one is refused, not loaded alone.
    #[tokio::test]
    async fn every_part_of_a_split_model_is_hashed_and_checked() {
        let dir = std::env::temp_dir().join(format!("dn-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("m-00001-of-00002.gguf");
        let second = dir.join("m-00002-of-00002.gguf");
        part_file(&first, 0, 2, b"one");
        part_file(&second, 1, 2, b"two");
        assert_eq!(part_files(&first).unwrap(), [first.clone(), second.clone()]);
        // A later part isn't a model to choose.
        let e = part_files(&second).unwrap_err();
        assert!(e.contains("isn't the first part"), "{e}");
        let (sha, rest) = hash_model(&first).await.unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(sha, hash_file(&first).await.unwrap());
        assert_eq!(rest[0], hash_file(&second).await.unwrap());
        assert_ne!(sha, rest[0]);
        let backend = |parts: Vec<String>| GgufBackground {
            model: first.to_string_lossy().into_owned(),
            checked: Some(CheckedModel {
                sha256: sha.clone(),
                parts_sha256: parts,
                accept_warnings: false,
            }),
            loader: Arc::new(ByPath),
        };
        // A record of the first part alone doesn't cover the model.
        let e = backend(Vec::new()).load().await.err().unwrap();
        assert!(e.contains("changed since it was chosen"), "{e}");
        // A later part that changed since: caught, not loaded unchecked.
        part_file(&second, 1, 2, b"changed");
        let e = backend(rest).load().await.err().unwrap();
        assert!(e.contains("changed since it was chosen"), "{e}");
        // The same file under a name that hides it is a split model all the same.
        let renamed = dir.join("renamed.gguf");
        std::fs::rename(&first, &renamed).unwrap();
        let e = part_files(&renamed).unwrap_err();
        assert!(e.contains("isn't named like part 1 of 2"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Node loads the Background model only if the file is the one that was checked when
    /// it was chosen, and says to choose it again otherwise. Neither case reaches the Hub.
    #[tokio::test]
    async fn the_background_model_must_be_the_file_that_was_checked() {
        let dir = std::env::temp_dir().join(format!("dn-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.gguf");
        std::fs::write(&file, b"not a model").unwrap();
        let model = file.to_string_lossy().into_owned();
        let none = GgufBackground {
            model: model.clone(),
            checked: None,
            loader: Arc::new(ByPath),
        };
        let e = none.load().await.err().unwrap();
        assert!(e.contains("needs setting again"), "{e}");
        let other = GgufBackground {
            model,
            checked: Some(CheckedModel {
                sha256: "00".repeat(32),
                parts_sha256: Vec::new(),
                accept_warnings: false,
            }),
            loader: Arc::new(ByPath),
        };
        let e = other.load().await.err().unwrap();
        assert!(e.contains("changed since it was chosen"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

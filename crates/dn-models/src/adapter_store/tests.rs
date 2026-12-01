use super::*;
use crate::adapter::tests::{CONFIG, base, dir, peft};
use crate::hub::HubConfig;
use crate::testserver::{Reply, serve};
use std::collections::HashMap;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const BASE_SHA256: &str = "5555555555555555555555555555555555555555555555555555555555555555";

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    for m in crate::migrations() {
        conn.execute_batch(m).unwrap();
    }
    conn
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn file(path: &str, size: u64, sha: Option<&str>) -> RepoFile {
    RepoFile {
        path: path.into(),
        size,
        sha256: sha.map(String::from),
    }
}

/// A Hub serving the adapter repo `o/lora` at [`SHA`] with `files` (path, bytes, LFS?).
async fn hub(files: &[(&str, Vec<u8>, bool)]) -> (crate::testserver::Server, HubClient) {
    let mut routes = HashMap::new();
    routes.insert(
        "/api/models/o/lora/revision/main".to_string(),
        Reply::json(&format!(
            r#"{{"id":"o/lora","sha":"{SHA}","cardData":{{"license":"apache-2.0"}}}}"#
        )),
    );
    let tree: Vec<String> = files
        .iter()
        .map(|(p, b, lfs)| {
            if *lfs {
                format!(
                    r#"{{"type":"file","path":"{p}","size":134,"lfs":{{"oid":"{}","size":{}}}}}"#,
                    sha256(b),
                    b.len()
                )
            } else {
                format!(r#"{{"type":"file","path":"{p}","size":{}}}"#, b.len())
            }
        })
        .collect();
    routes.insert(
        format!("/api/models/o/lora/tree/{SHA}?recursive=true"),
        Reply::json(&format!("[{}]", tree.join(","))),
    );
    for (p, b, _) in files {
        routes.insert(
            format!("/o/lora/resolve/{SHA}/{p}"),
            Reply::bytes(b.clone()).with_ranges(),
        );
    }
    let s = serve(routes).await;
    let c = HubClient::new(HubConfig {
        endpoint: Some(s.url.clone()),
        token: None,
        send_token_to_endpoint: false,
    })
    .unwrap();
    (s, c)
}

fn downloaded(s: &crate::testserver::Server, path: &str) -> bool {
    s.requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| r.contains(&format!("/resolve/{SHA}/{path}").to_ascii_lowercase()))
}

fn peft_repo(config: &str) -> Vec<(&'static str, Vec<u8>, bool)> {
    vec![
        ("adapter_config.json", config.as_bytes().to_vec(), false),
        ("adapter_model.safetensors", peft(8), true),
        ("README.md", b"# An adapter".to_vec(), false),
    ]
}

fn curated() -> Upstream {
    Upstream {
        repo: "org/Base-8".into(),
        curated: true,
    }
}

#[test]
fn the_upstream_is_curated_first_and_a_page_is_only_a_claim() {
    let entry = |up: Option<&str>| CatalogEntry {
        upstream: up.map(String::from),
        ..crate::Catalog::builtin().models[0].clone()
    };
    let manifest = |claim: Option<&str>| SourceManifest {
        source: "huggingface".into(),
        endpoint: String::new(),
        repo: "x/y-GGUF".into(),
        revision: SHA.into(),
        files: vec![],
        license: LicenseInfo::classify(None, None, None),
        card_url: String::new(),
        downloaded_at: 0,
        claimed_upstream: claim.map(String::from),
        chat_template: None,
    };
    let e = entry(Some("org/Base-8"));
    assert_eq!(upstream(Some(&e), None).unwrap(), curated());
    assert_eq!(
        upstream(Some(&e), Some(&manifest(Some("ORG/base-8")))).unwrap(),
        curated()
    );
    let err = upstream(Some(&e), Some(&manifest(Some("evil/Other")))).unwrap_err();
    assert_eq!(
        err.to_string(),
        "this model's page says it's based on evil/Other, but it's org/Base-8"
    );
    assert_eq!(
        upstream(Some(&entry(None)), Some(&manifest(Some("org/Base-8")))).unwrap(),
        Upstream {
            repo: "org/Base-8".into(),
            curated: false
        }
    );
    let err = upstream(None, Some(&manifest(None))).unwrap_err();
    assert!(err.to_string().contains("can't take adapters"), "{err}");
    // Every chat model in the catalogue has a curated upstream.
    for m in crate::Catalog::builtin().models {
        let chat = !m.id.starts_with("nomic-embed");
        assert_eq!(m.upstream.is_some(), chat, "{}", m.id);
    }
}

#[test]
fn only_safetensors_or_gguf_with_a_checksum_is_picked() {
    let sha = "a".repeat(64);
    let s = Some(sha.as_str());
    let peft = [
        file("adapter_config.json", 10, None),
        file("adapter_model.safetensors", 99, s),
    ];
    assert!(matches!(pick(&peft).unwrap(), Source::Peft { .. }));
    // Safetensors next to a pickle copy: the safetensors one, never the pickle.
    let both = [
        peft[0].clone(),
        peft[1].clone(),
        file("adapter_model.bin", 99, s),
    ];
    assert!(
        matches!(pick(&both).unwrap(), Source::Peft { weights, .. } if weights.path.ends_with(".safetensors"))
    );
    assert_eq!(
        pick(&[file("lora-f16.gguf", 99, s)]).unwrap(),
        Source::Gguf(file("lora-f16.gguf", 99, s))
    );
    let refused = |files: &[RepoFile], why: &str| {
        let e = pick(files).unwrap_err().to_string();
        assert!(e.contains(why), "{why}: {e}");
    };
    refused(
        &[peft[0].clone(), file("adapter_model.bin", 99, s)],
        "pickle",
    );
    refused(&[file("model.pt", 99, s)], "pickle");
    refused(
        &[file("a.gguf", 9, s), file("b.gguf", 9, s)],
        "several GGUF",
    );
    refused(&[file("README.md", 9, None)], "no adapter");
    refused(
        &[peft[0].clone(), file("adapter_model.safetensors", 99, None)],
        "no checksum",
    );
}

#[test]
fn the_store_refuses_ids_and_paths_outside_it() {
    let d = dir("store-paths");
    let store = Store::open(&d).unwrap();
    assert!(store.checked_path("../../etc").is_err());
    assert!(
        store
            .checked_path("ABCDEF0123456789abcdef0123456789")
            .is_err()
    );
    let id = "0123456789abcdef0123456789abcdef";
    assert!(
        store
            .checked_path(id)
            .unwrap_err()
            .to_string()
            .contains("moved or replaced")
    );
    #[cfg(unix)]
    {
        // A symlink to a file outside the store, in place of the file or of its directory.
        let outside = d.join("outside.gguf");
        std::fs::write(&outside, b"GGUF").unwrap();
        let id_dir = d.join("adapters").join(id);
        std::fs::create_dir_all(&id_dir).unwrap();
        std::os::unix::fs::symlink(&outside, id_dir.join("adapter.gguf")).unwrap();
        assert!(store.checked_path(id).is_err());
        std::fs::remove_dir_all(&id_dir).unwrap();
        let elsewhere = d.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("adapter.gguf"), b"GGUF").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &id_dir).unwrap();
        assert!(store.checked_path(id).is_err());
        // A store directory that's a symlink isn't opened.
        let d2 = dir("store-link");
        std::os::unix::fs::symlink(&elsewhere, d2.join("adapters")).unwrap();
        assert!(Store::open(&d2).is_err());
        let _ = std::fs::remove_dir_all(&d2);
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test]
async fn an_adapter_is_added_checked_attached_and_removed() {
    let d = dir("store-add");
    let store = Store::open(&d).unwrap();
    let conn = db();
    let (s, hub) = hub(&peft_repo(CONFIG)).await;
    let llama = base("llama");
    let up = curated();
    let target = Target {
        gguf: &llama,
        upstream: &up,
        sha256: BASE_SHA256,
    };
    let a = add(&conn, &hub, &store, "o/lora", None, &target, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!((a.repo.as_str(), a.revision.as_str()), ("o/lora", SHA));
    assert_eq!((a.base_repo.as_str(), a.base_curated), ("org/Base-8", true));
    assert_eq!(a.base_sha256, BASE_SHA256);
    assert_eq!(a.format, "peft");
    assert_eq!(a.source_sha256, sha256(&peft(8)));
    assert_eq!(list(&conn).unwrap(), vec![a.clone()]);
    assert!(
        !d.join("adapters").join(&a.id).join(".download").exists(),
        "nothing staged is left"
    );

    let c = attachable(&conn, &store, &a.id, &target).unwrap();
    assert_eq!(c.id(), a.id);
    assert_eq!(c.base_sha256(), BASE_SHA256, "it names the model it's for");
    let path = store.checked_path(&a.id).unwrap();
    let (id, mut held, sha, at) = c.into_parts().unwrap();
    assert_eq!((id.as_str(), at.as_path()), (a.id.as_str(), path.as_path()));
    assert_eq!(sha, a.file_sha256);
    assert_eq!(
        sha256_of(&mut held).unwrap(),
        sha,
        "the handle is the checked file"
    );
    drop(held);
    let original = std::fs::read(&path).unwrap();
    #[cfg(unix)]
    {
        // Another file renamed over the checked one after the check, even with the same
        // bytes: the held file was unlinked (its change time moved), so it's refused.
        let c = attachable(&conn, &store, &a.id, &target).unwrap();
        let copy = path.with_file_name("copy.gguf");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::rename(&copy, &path).unwrap();
        let e = c.into_parts().unwrap_err().to_string();
        assert!(e.contains("moved or replaced"), "{e}");
        // Another file's bytes there: attaching again refuses them.
        let other = path.with_file_name("other.gguf");
        std::fs::write(&other, b"GGUF but not the adapter").unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert!(attachable(&conn, &store, &a.id, &target).is_err());
        std::fs::write(&path, &original).unwrap();

        // Written in place after the check: refused.
        let c = attachable(&conn, &store, &a.id, &target).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|mut w| std::io::Write::write_all(&mut w, b"XXXX"))
            .unwrap();
        let e = c.into_parts().unwrap_err().to_string();
        assert!(e.contains("moved or replaced"), "{e}");
        std::fs::write(&path, &original).unwrap();

        // A symlink in place of the file, to the same bytes: refused.
        let kept = path.with_file_name("kept.gguf");
        std::fs::rename(&path, &kept).unwrap();
        std::os::unix::fs::symlink(&kept, &path).unwrap();
        assert!(attachable(&conn, &store, &a.id, &target).is_err());
        assert!(open_stored(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&kept, &path).unwrap();
    }
    #[cfg(windows)]
    {
        // While it's held, the file can't be written, renamed over or deleted.
        let c = attachable(&conn, &store, &a.id, &target).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        let other = path.with_file_name("other.gguf");
        std::fs::write(&other, b"GGUF but not the adapter").unwrap();
        assert!(std::fs::rename(&other, &path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        let (_, mut held, sha, _) = c.into_parts().unwrap();
        assert_eq!(sha256_of(&mut held).unwrap(), sha);
        drop(held);
        std::fs::remove_file(&other).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);
    // Adding it again is refused, and leaves the stored one alone.
    let e = add(&conn, &hub, &store, "o/lora", None, &target, &mut |_, _| {})
        .await
        .unwrap_err();
    assert!(e.to_string().contains("already added"), "{e}");
    assert!(attachable(&conn, &store, &a.id, &target).is_ok());

    // Another copy of the model, another upstream, or a changed file: refused.
    let six = "6".repeat(64);
    let swapped = Target {
        sha256: &six,
        ..target
    };
    let e = attachable(&conn, &store, &a.id, &swapped)
        .unwrap_err()
        .to_string();
    assert!(e.contains("the model changed"), "{e}");
    let other = Upstream {
        repo: "org/Other-8".into(),
        curated: true,
    };
    let e = attachable(
        &conn,
        &store,
        &a.id,
        &Target {
            upstream: &other,
            ..target
        },
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("trained on org/Base-8"), "{e}");
    let path = store.checked_path(&a.id).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    let e = attachable(&conn, &store, &a.id, &target)
        .unwrap_err()
        .to_string();
    assert!(e.contains("file changed"), "{e}");

    remove(&conn, &store, &a.id).unwrap();
    assert!(list(&conn).unwrap().is_empty());
    assert!(!d.join("adapters").join(&a.id).exists());
    assert!(attachable(&conn, &store, &a.id, &target).is_err());
    drop(s);
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test]
async fn an_adapter_for_another_model_is_refused_before_its_weights_are_downloaded() {
    let d = dir("store-refuse");
    let store = Store::open(&d).unwrap();
    let conn = db();
    let llama = base("llama");
    let up = curated();
    let target = Target {
        gguf: &llama,
        upstream: &up,
        sha256: BASE_SHA256,
    };
    // Trained on another repo.
    let other = CONFIG.replace("org/Base-8", "org/Other-8");
    let (s, hub_other) = hub(&peft_repo(&other)).await;
    let e = add(
        &conn,
        &hub_other,
        &store,
        "o/lora",
        None,
        &target,
        &mut |_, _| {},
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(e.contains("trained on org/Other-8"), "{e}");
    assert!(downloaded(&s, "adapter_config.json"));
    assert!(!downloaded(&s, "adapter_model.safetensors"));
    // Not plain LoRA.
    let dora = CONFIG.replace("\"use_dora\":false", "\"use_dora\":true");
    let (s, hub_dora) = hub(&peft_repo(&dora)).await;
    assert!(
        add(
            &conn,
            &hub_dora,
            &store,
            "o/lora",
            None,
            &target,
            &mut |_, _| {}
        )
        .await
        .is_err()
    );
    assert!(!downloaded(&s, "adapter_model.safetensors"));
    // Pickle only: nothing is fetched at all.
    let (s, hub_pickle) = hub(&[
        ("adapter_config.json", CONFIG.as_bytes().to_vec(), false),
        ("adapter_model.bin", vec![0; 64], true),
    ])
    .await;
    let e = add(
        &conn,
        &hub_pickle,
        &store,
        "o/lora",
        None,
        &target,
        &mut |_, _| {},
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(e.contains("pickle"), "{e}");
    assert!(!downloaded(&s, "adapter_model.bin") && !downloaded(&s, "adapter_config.json"));
    // Shapes that don't fit are only known from the weights: downloaded, then refused,
    // and nothing is kept.
    let (_s, hub_wide) = hub(&[
        ("adapter_config.json", CONFIG.as_bytes().to_vec(), false),
        ("adapter_model.safetensors", peft(16), true),
    ])
    .await;
    let e = add(
        &conn,
        &hub_wide,
        &store,
        "o/lora",
        None,
        &target,
        &mut |_, _| {},
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(e.contains("takes 8 inputs here"), "{e}");
    assert!(list(&conn).unwrap().is_empty());
    let left: Vec<_> = std::fs::read_dir(d.join("adapters"))
        .unwrap()
        .flatten()
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test]
async fn what_an_interrupted_add_left_is_cleared_by_the_next_one() {
    let d = dir("store-stale");
    let store = Store::open(&d).unwrap();
    let conn = db();
    let (_s, hub) = hub(&peft_repo(CONFIG)).await;
    let llama = base("llama");
    let up = curated();
    let target = Target {
        gguf: &llama,
        upstream: &up,
        sha256: BASE_SHA256,
    };
    // A crash during conversion left a `.partial` and a download, and no catalogue row.
    let id = adapter_id("o/lora", SHA);
    let left = d.join("adapters").join(&id);
    std::fs::create_dir_all(left.join(".download")).unwrap();
    std::fs::write(left.join("adapter.gguf.partial"), b"half").unwrap();
    std::fs::write(left.join(".download/weights.part"), b"half").unwrap();
    let a = add(&conn, &hub, &store, "o/lora", None, &target, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(a.id, id);
    assert!(!left.join("adapter.gguf.partial").exists());
    assert!(!left.join(".download").exists());
    assert!(attachable(&conn, &store, &id, &target).is_ok());
    let _ = std::fs::remove_dir_all(&d);
}

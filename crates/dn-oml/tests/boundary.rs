//! The trust boundary (ADR-0030 §2, §8): an app's requests never reach the person's chats,
//! memory, knowledge, tools, connected services, device group or data. This test reads the
//! resolved dependency graph from `cargo metadata` and fails if dn-oml reaches any workspace
//! crate (`dn-*`, `almend-*` or any other workspace member) outside an allowlist, directly or
//! through another crate, in normal, build or dev dependencies. A new crate fails until it is
//! deliberately added here.

use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::process::Command;

/// The workspace crates dn-oml may reach.
const ALLOWED: &[&str] = &[
    "dn-core",
    "dn-models",
    // Dev dependency only: the migration tests open a database with it.
    "dn-store",
    // Reached through dn-models (its Hugging Face token); ADR-0030 §8 also names it for the
    // OML endpoint key, which arrives in phase 2.
    "dn-secrets",
];

/// Reads the full graph for every target platform, so a dependency that only one platform
/// builds still counts. Not `--offline`: a machine's package cache may lack crates for other
/// platforms (CI's macOS runner did), and cargo fetches them when needed. `--locked` keeps
/// the lock file unchanged.
fn metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
        ])
        .arg(manifest)
        .output()
        .expect("cargo metadata runs");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cargo metadata prints JSON")
}

/// Every package reachable from `root`: its own dependencies of every kind, then normal and
/// build dependencies onward (a dependency's dev dependencies are not built for it). Each is
/// returned by its package id, with its path as `root -> … -> package`.
fn reachable<'m>(meta: &'m Value, root: &str) -> HashMap<&'m str, String> {
    let names = names(meta);
    let nodes: HashMap<&str, &Value> = meta["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    let root_id = names
        .iter()
        .find(|(_, n)| **n == root)
        .map(|(id, _)| *id)
        .expect("dn-oml is in the workspace");

    let mut paths = HashMap::new();
    let mut seen = HashSet::from([root_id]);
    let mut queue = VecDeque::from([(root_id, root.to_string())]);
    while let Some((id, path)) = queue.pop_front() {
        for dep in nodes[id]["deps"].as_array().unwrap() {
            let kinds = dep["dep_kinds"].as_array().unwrap();
            let followed = id == root_id || kinds.iter().any(|k| k["kind"].as_str() != Some("dev"));
            if !followed {
                continue;
            }
            let dep_id = dep["pkg"].as_str().unwrap();
            if seen.insert(dep_id) {
                let p = format!("{path} -> {}", names[dep_id]);
                paths.insert(dep_id, p.clone());
                queue.push_back((dep_id, p));
            }
        }
    }
    paths
}

fn names(meta: &Value) -> HashMap<&str, &str> {
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect()
}

/// The reachable workspace crates outside `allowed`, with their paths.
fn outside(meta: &Value, allowed: &[&str]) -> Vec<String> {
    let names = names(meta);
    let members: HashSet<&str> = meta["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap())
        .collect();
    let mut bad: Vec<String> = reachable(meta, "dn-oml")
        .into_iter()
        .filter(|(id, _)| {
            let name = names[id];
            members.contains(id) || name.starts_with("dn-") || name.starts_with("almend-")
        })
        .filter(|(id, _)| !allowed.contains(&names[id]))
        .map(|(_, path)| path)
        .collect();
    bad.sort();
    bad
}

#[test]
fn dn_oml_reaches_only_allowed_workspace_crates() {
    let meta = metadata();
    let names = names(&meta);
    let found: HashSet<&str> = reachable(&meta, "dn-oml")
        .keys()
        .map(|id| names[id])
        .collect();
    // The walk itself works: crates dn-oml does use are found.
    for expected in ["dn-core", "dn-models", "rusqlite", "dn-store"] {
        assert!(found.contains(expected), "{expected} not found: {found:?}");
    }
    let bad = outside(&meta, ALLOWED);
    assert!(
        bad.is_empty(),
        "dn-oml must not reach these (ADR-0030 §2); add a crate to ALLOWED only after review: {bad:#?}"
    );
}

#[test]
fn the_allowlist_check_can_fail() {
    // Without dn-secrets on the list, the check names the path that reaches it.
    let meta = metadata();
    let bad = outside(&meta, &["dn-core", "dn-models", "dn-store"]);
    assert_eq!(bad, ["dn-oml -> dn-models -> dn-secrets"]);
}

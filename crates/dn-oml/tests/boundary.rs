//! The trust boundary (ADR-0030 §2, §8): an app's requests never reach the person's chats,
//! memory, knowledge, tools, connected services, device group or data. This test reads the
//! resolved dependency graph from `cargo metadata` and fails if dn-oml depends on any crate
//! that holds them, directly or through another crate, in normal, build or dev dependencies.

use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::process::Command;

const FORBIDDEN: &[&str] = &[
    "dn-agent",
    "dn-memory",
    "dn-knowledge",
    "dn-tools",
    "dn-connect",
    "dn-sync",
    "dn-runtime",
    "dn-data",
];

fn metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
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
/// build dependencies onward (a dependency's dev dependencies are not built for it). Each
/// path is returned as `root -> … -> package`.
fn reachable(meta: &Value, root: &str) -> HashMap<String, String> {
    let names: HashMap<&str, &str> = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect();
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
                paths.insert(names[dep_id].to_string(), p.clone());
                queue.push_back((dep_id, p));
            }
        }
    }
    paths
}

#[test]
fn dn_oml_never_depends_on_the_persons_data_or_device_group() {
    let meta = metadata();
    let deps = reachable(&meta, "dn-oml");
    // The walk itself works: crates dn-oml does use are found.
    for expected in ["dn-core", "dn-models", "rusqlite", "dn-store"] {
        assert!(
            deps.contains_key(expected),
            "{expected} not found: {deps:?}"
        );
    }
    let broken: Vec<&String> = FORBIDDEN.iter().filter_map(|f| deps.get(*f)).collect();
    assert!(
        broken.is_empty(),
        "dn-oml must not depend on these (ADR-0030 §2): {broken:#?}"
    );
}

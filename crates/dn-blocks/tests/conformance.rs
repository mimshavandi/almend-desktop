//! Conformance with the A2UI v1.0 specification (a2ui-project/a2ui@e2f96e735fae).
//!
//! The upstream files in `tests/upstream/` are copied unchanged (Apache-2.0, see NOTICE).
//! Three things are checked: our `catalog.json` is a valid catalog by upstream's
//! `catalog_definition.json`; upstream's own catalog test cases give the verdicts they expect
//! under the same validation set-up; and every block our engine accepts is also a valid
//! `agent_to_renderer.json` message. Upstream's `Component` checks only the envelope, so the
//! last alone proves little; the first two are the stronger checks (ADR-0034 §3).

use jsonschema::{Registry, Resource, Validator};
use serde_json::{Value, json};

fn read(path: &str) -> Value {
    let p = format!("{}/tests/upstream/{path}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}")))
        .unwrap()
}

/// A validator for one upstream schema, with its siblings registered so relative references
/// (`common_types.json#/$defs/…`) resolve without the network.
fn upstream(name: &str) -> Validator {
    let mut registry = Registry::new();
    for f in [
        "common_types.json",
        "agent_to_renderer.json",
        "catalog_definition.json",
    ] {
        let doc = read(f);
        let uri = doc["$id"].as_str().unwrap().to_owned();
        registry = registry
            .add(uri, Resource::from_contents(doc))
            .expect("register");
    }
    let registry = registry.prepare().expect("registry");
    jsonschema::options()
        .with_registry(&registry)
        .build(&read(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn our_catalog_is_a_valid_a2ui_catalog() {
    let v = upstream("catalog_definition.json");
    let cat = dn_blocks::catalog();
    let problems: Vec<String> = v.iter_errors(cat).map(|e| e.to_string()).collect();
    assert!(problems.is_empty(), "{problems:#?}");
    assert_eq!(
        cat["protocolVersion"], "1.0",
        "the default is 0.9, so say 1.0"
    );
    assert!(cat["components"].get("Surface").is_none());
    assert!(cat["$defs"]["anyComponent"].is_object());
    assert!(cat["$defs"]["anyFunction"].is_object());
}

#[test]
fn a_catalog_that_breaks_the_upstream_rules_is_caught() {
    // The check above must be able to fail.
    let v = upstream("catalog_definition.json");
    let mut cat = dn_blocks::catalog().clone();
    cat.as_object_mut().unwrap().remove("catalogId");
    assert!(!v.is_valid(&cat));
    let mut cat = dn_blocks::catalog().clone();
    cat["components"]["Surface"] = json!({"type": "object"});
    assert!(!v.is_valid(&cat));
}

#[test]
fn upstreams_catalog_cases_give_the_expected_verdicts() {
    let v = upstream("catalog_definition.json");
    let mut n = 0;
    for file in [
        "cases/catalog_schema_relaxation.json",
        "cases/composition_constraints.json",
    ] {
        let suite = read(file);
        assert_eq!(suite["schema"], "catalog_definition.json");
        for t in suite["tests"].as_array().unwrap() {
            let want = t["valid"].as_bool().unwrap();
            assert_eq!(v.is_valid(&t["data"]), want, "{file}: {}", t["description"]);
            n += 1;
        }
    }
    assert_eq!(n, 13);
}

fn blocks() -> Vec<Value> {
    [
        json!({"id":"root","component":"Chart","kind":"pie","title":"Costs","unit":"€","points":[{"label":"A","value":1},{"label":"B","value":2}]}),
        json!({"id":"root","component":"KPI","label":"Revenue","value":"12,400","trend":"up"}),
        json!({"id":"root","component":"Table","columns":["a","b"],"rows":[["x",1]]}),
        json!({"id":"root","component":"Status","level":"ok","title":"Fine","text":"a\nb"}),
        json!({"id":"root","component":"ActionButton","label":"Go","action":{"event":{"name":"send_message"}}}),
        json!({"id":"root","component":"Form","fields":[{"name":"a","label":"A","kind":"choice","options":["x"]}],"submitLabel":"Ok","action":{"event":{"name":"submit_form"}}}),
        json!({"id":"root","component":"List","kind":"bullet","items":["a","b"]}),
        json!({"id":"root","component":"ProgressBar","label":"Steps","value":7,"max":10}),
        json!({"id":"root","component":"Choices","title":"Which one?","options":["A","B"]}),
    ]
    .into_iter()
    .map(|c| {
        json!({"version":"1.0","createSurface":{"surfaceId":"s1","catalogId":dn_blocks::CATALOG_ID,"components":[c]}})
    })
    .collect()
}

#[test]
fn every_block_our_engine_accepts_is_a_valid_upstream_message() {
    let upstream_messages = upstream("agent_to_renderer.json");
    for b in blocks() {
        dn_blocks::check_value(&b).unwrap_or_else(|e| panic!("{b}: {e:?}"));
        let problems: Vec<String> = upstream_messages
            .iter_errors(&b)
            .map(|e| e.to_string())
            .collect();
        assert!(problems.is_empty(), "{b}: {problems:#?}");
    }
}

#[test]
fn every_component_in_the_catalog_has_a_block_here() {
    let have: Vec<String> = blocks()
        .iter()
        .map(|b| {
            b["createSurface"]["components"][0]["component"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let mut want: Vec<String> = dn_blocks::catalog()["components"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    want.sort();
    let mut have = have;
    have.sort();
    assert_eq!(
        have, want,
        "a new catalog component needs a conformance example"
    );
}

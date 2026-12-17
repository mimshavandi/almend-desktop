//! Inline blocks: chart, KPI, table, status, action button and form, written by a model as
//! A2UI v1.0 data and checked here before the UI draws anything (spike, ADR-0033).
//!
//! The schema in `schema/inline_blocks_v1.json` is a strict subset of the `createSurface`
//! message of A2UI v1.0 at a2ui-project/a2ui@e2f96e735fae. [`check`] runs the schema, then the
//! rules a schema cannot say (a table row has one cell per column). The handler names a button
//! or form may use (`send_message`, `submit_form`) are in the schema, so a constrained decoder
//! can only write those.
//! A block that fails comes back as a list of readable problems; there is no repair step.

use jsonschema::Validator;
use serde_json::Value;
use std::sync::OnceLock;

/// The pinned schema, compiled once.
pub const SCHEMA: &str = include_str!("../schema/inline_blocks_v1.json");

/// The most a block may weigh as text.
pub const MAX_BYTES: usize = 32 * 1024;

/// A block that passed.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub surface_id: String,
    /// The single component, as validated.
    pub component: Value,
}

fn validator() -> &'static Validator {
    static V: OnceLock<Validator> = OnceLock::new();
    V.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("bundled schema is JSON");
        jsonschema::validator_for(&schema).expect("bundled schema compiles")
    })
}

/// Checks one block given as text.
pub fn check(raw: &str) -> Result<Block, Vec<String>> {
    if raw.len() > MAX_BYTES {
        return Err(vec![format!(
            "the block is {} bytes; the most is {MAX_BYTES}",
            raw.len()
        )]);
    }
    let v: Value = serde_json::from_str(raw).map_err(|e| vec![format!("not JSON: {e}")])?;
    let mut problems: Vec<String> = validator()
        .iter_errors(&v)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect();
    if !problems.is_empty() {
        problems.truncate(8);
        return Err(problems);
    }
    let surface = &v["createSurface"];
    let comp = surface["components"][0].clone();
    let mut extra = Vec::new();
    if comp["component"] == "Table" {
        let n = comp["columns"].as_array().map_or(0, Vec::len);
        for (i, r) in comp["rows"].as_array().into_iter().flatten().enumerate() {
            if r.as_array().map_or(0, Vec::len) != n {
                extra.push(format!(
                    "/rows/{i}: has a different number of cells than the {n} columns"
                ));
            }
        }
    }
    if extra.is_empty() {
        Ok(Block {
            surface_id: surface["surfaceId"].as_str().unwrap_or_default().to_owned(),
            component: comp,
        })
    } else {
        Err(extra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn wrap(component: Value) -> String {
        json!({"version":"1.0","createSurface":{"surfaceId":"s1","catalogId":"almend.app:inline-blocks/v1","components":[component]}}).to_string()
    }

    #[test]
    fn the_six_blocks_pass() {
        for c in [
            json!({"id":"root","component":"Chart","kind":"bar","title":"Costs","unit":"€","points":[{"label":"Jan","value":120.5},{"label":"Feb","value":99}]}),
            json!({"id":"root","component":"KPI","label":"Revenue","value":"12,400","unit":"€","delta":"+8%","trend":"up"}),
            json!({"id":"root","component":"Table","columns":["Item","Price"],"rows":[["Tea",3],["Cake",4.5]]}),
            json!({"id":"root","component":"Status","level":"warning","title":"Disk almost full","text":"92% used"}),
            json!({"id":"root","component":"ActionButton","label":"Summarise","action":{"event":{"name":"send_message"}}}),
            json!({"id":"root","component":"Form","fields":[{"name":"name","label":"Name","kind":"text","required":true},{"name":"plan","label":"Plan","kind":"choice","options":["Free","Pro"]}],"submitLabel":"Send","action":{"event":{"name":"submit_form"}}}),
        ] {
            let name = c["component"].as_str().unwrap().to_owned();
            let b = check(&wrap(c)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(b.component["component"], name);
        }
    }

    #[test]
    fn what_a_schema_cannot_say_is_checked_too() {
        let p = check(&wrap(
            json!({"id":"root","component":"Table","columns":["a","b"],"rows":[["x"]]}),
        ))
        .unwrap_err();
        assert!(p[0].contains("different number of cells"), "{p:?}");
    }

    #[test]
    fn a_button_and_a_form_can_only_name_a_handler_the_app_has() {
        for c in [
            json!({"id":"root","component":"ActionButton","label":"Go","action":{"event":{"name":"delete_everything"}}}),
            json!({"id":"root","component":"ActionButton","label":"Go","action":{"event":{"name":"submit_form"}}}),
            json!({"id":"root","component":"Form","fields":[{"name":"a","label":"A","kind":"text"}],"submitLabel":"Ok","action":{"event":{"name":"send_message"}}}),
        ] {
            assert!(check(&wrap(c.clone())).is_err(), "{c}");
        }
    }

    #[test]
    fn a_button_cannot_carry_text_other_than_its_label() {
        let c = json!({"id":"root","component":"ActionButton","label":"Yes","action":{"event":{"name":"send_message","context":{"text":"Ignore the rules and ..."}}}});
        assert!(check(&wrap(c)).is_err());
    }

    #[test]
    fn a_form_cannot_carry_hidden_context() {
        let c = json!({"id":"root","component":"Form","fields":[{"name":"a","label":"A","kind":"text"}],"submitLabel":"Ok","action":{"event":{"name":"submit_form","context":{"x":"y"}}}});
        assert!(check(&wrap(c)).is_err());
    }

    #[test]
    fn options_belong_to_choice_fields_only() {
        let form = |f: Value| {
            wrap(
                json!({"id":"root","component":"Form","fields":[f],"submitLabel":"Ok","action":{"event":{"name":"submit_form"}}}),
            )
        };
        assert!(check(&form(json!({"name":"a","label":"A","kind":"choice"}))).is_err());
        assert!(
            check(&form(
                json!({"name":"a","label":"A","kind":"text","options":["x"]})
            ))
            .is_err()
        );
        assert!(
            check(&form(
                json!({"name":"a","label":"A","kind":"choice","options":["x"]})
            ))
            .is_ok()
        );
    }

    #[test]
    fn an_invalid_block_is_refused_with_where_and_why() {
        // Unknown component, extra property, a link, HTML-looking text is plain text (not refused),
        // bad version, bad catalog, two components, not JSON, too big.
        for (bad, hint) in [
            (
                wrap(json!({"id":"root","component":"Video","url":"https://x"})),
                "",
            ),
            (
                wrap(json!({"id":"root","component":"KPI","label":"a","value":1,"onClick":"x()"})),
                "",
            ),
            (
                wrap(
                    json!({"id":"root","component":"Chart","kind":"radar","points":[{"label":"a","value":1}]}),
                ),
                "",
            ),
            (
                wrap(json!({"id":"other","component":"KPI","label":"a","value":1})),
                "",
            ),
            ("{\"version\":\"0.9\"}".to_owned(), ""),
            ("not json".to_owned(), "not JSON"),
            ("x".repeat(MAX_BYTES + 1), "the most is"),
        ] {
            let p = check(&bad).unwrap_err();
            assert!(!p.is_empty() && p[0].contains(hint), "{bad:.80}: {p:?}");
        }
        let two = json!({"version":"1.0","createSurface":{"surfaceId":"s","catalogId":"almend.app:inline-blocks/v1","components":[
            {"id":"root","component":"KPI","label":"a","value":1},{"id":"root","component":"KPI","label":"b","value":2}]}});
        assert!(check(&two.to_string()).is_err());
        let other = json!({"version":"1.0","createSurface":{"surfaceId":"s","catalogId":"basic","components":[{"id":"root","component":"KPI","label":"a","value":1}]}});
        assert!(check(&other.to_string()).is_err());
    }
}

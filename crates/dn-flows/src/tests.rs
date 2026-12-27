use super::*;

/// A catalogue with one read capability: an artifact's text by id.
pub(crate) struct Cat;

impl Catalogue for Cat {
    fn capability(&self, name: &str) -> Option<Capability> {
        if name == "note.send" {
            // Written the way generated tool schemas are: a `$ref` into `$defs`, and inputs
            // with rules beyond a type.
            return Some(Capability {
                input: json!({
                    "type": "object",
                    "properties": {
                        "to": {"$ref": "#/$defs/Person"},
                        "kind": {"type": "string", "enum": ["short", "long"]},
                        "body": {"$ref": "#/$defs/Text"},
                        "count": {"type": "number"},
                        "note": {"type": ["string", "null"], "description": "Optional."},
                        "label": {"$ref": "#/$defs/Text", "enum": ["a", "b"]},
                        "code": {"const": "x"},
                        "either": {"anyOf": [{"type": "string"}, {"type": "null"}]},
                        "never": false,
                        "anything": true,
                        "chain": {"$ref": "#/$defs/Alias"},
                        "lost": {"$ref": "#/$defs/Missing"}
                    },
                    "$defs": {
                        "Person": {"type": "string", "pattern": "^[a-z]+$"},
                        "Text": {"type": "string", "title": "Text"},
                        "Alias": {"$ref": "#/$defs/Text"}
                    }
                }),
                output: json!({"type": "object", "properties": {}}),
                tier: RiskTier::LowWrite,
            });
        }
        (name == "artifact.read").then(|| Capability {
            input: json!({
                "type": "object",
                "properties": {"artifact_id": {"type": "string", "minLength": 1}},
                "required": ["artifact_id"]
            }),
            output: json!({
                "type": "object",
                "properties": {"text": {"type": "string"}, "version": {"type": "integer"}}
            }),
            tier: RiskTier::Read,
        })
    }
}

/// The first slice: every weekday at 8, read an artifact, summarise it, notify.
pub(crate) fn slice() -> Value {
    json!({
        "trigger": {
            "type": "time",
            "schedule": {"kind": "daily_at", "hour": 8, "minute": 0},
            "days": ["monday", "tuesday", "wednesday", "thursday", "friday"]
        },
        "steps": [
            {"id": "read", "kind": {"type": "tool", "capability": "artifact.read",
                "args": {"artifact_id": {"value": "art-1"}}}},
            {"id": "summarise", "kind": {"type": "model",
                "instruction": "Summarise this in three lines.",
                "inputs": {"notes": {"ref": {"step": "read", "field": "text"}}}}},
            {"id": "tell", "kind": {"type": "notify",
                "title": {"value": "Morning notes"},
                "body": {"ref": {"step": "summarise", "field": "text"}}}}
        ],
        "edges": [
            {"from": "trigger", "to": "read"},
            {"from": "read", "to": "summarise"},
            {"from": "summarise", "to": "tell"}
        ]
    })
}

fn parse(v: Value) -> Flow {
    serde_json::from_value(v).expect("parses")
}

fn problems(v: Value) -> Vec<ProblemKind> {
    validate(&parse(v), &Cat)
        .expect_err("has problems")
        .into_iter()
        .map(|p| p.kind)
        .collect()
}

#[test]
fn the_first_slice_passes_and_round_trips() {
    let flow = parse(slice());
    assert_eq!(validate(&flow, &Cat), Ok(()));
    let again: Flow = serde_json::from_value(serde_json::to_value(&flow).unwrap()).unwrap();
    assert_eq!(again, flow);
}

#[test]
fn unknown_keys_are_refused_everywhere() {
    let mut v = slice();
    v["steps"][2]["kind"]["run_without_asking"] = json!(true);
    assert!(serde_json::from_value::<Flow>(v).is_err());
    let mut v = slice();
    v["steps"][0]["allowed"] = json!(true);
    assert!(serde_json::from_value::<Flow>(v).is_err());
    let mut v = slice();
    v["grants"] = json!([]);
    assert!(serde_json::from_value::<Flow>(v).is_err());
    let mut v = slice();
    v["steps"][0]["kind"]["type"] = json!("shell");
    assert!(serde_json::from_value::<Flow>(v).is_err());
    // The schedule type from dn-plugin-api ignores unknown keys; a flow doesn't.
    let mut v = slice();
    v["trigger"]["schedule"]["secs"] = json!(60);
    assert!(serde_json::from_value::<Flow>(v).is_err());
}

#[test]
fn ids_must_be_simple_and_unique() {
    let mut v = slice();
    v["steps"][1]["id"] = json!("read");
    assert!(problems(v).contains(&ProblemKind::DuplicateId));
    for bad in ["", "Read", "a b", "trigger", &"x".repeat(MAX_ID_LEN + 1)] {
        let mut v = slice();
        v["steps"][0]["id"] = json!(bad);
        assert!(problems(v).contains(&ProblemKind::BadId), "{bad:?}");
    }
}

#[test]
fn step_count_is_limited() {
    let mut v = slice();
    v["steps"] = json!([]);
    v["edges"] = json!([]);
    assert_eq!(problems(v), vec![ProblemKind::NoSteps]);

    let mut v = slice();
    let steps: Vec<Value> = (0..=MAX_STEPS)
        .map(|i| {
            json!({"id": format!("n{i}"), "kind": {"type": "notify",
            "title": {"value": "t"}, "body": {"value": "b"}}})
        })
        .collect();
    let edges: Vec<Value> = (0..=MAX_STEPS)
        .map(|i| json!({"from": "trigger", "to": format!("n{i}")}))
        .collect();
    v["steps"] = json!(steps);
    v["edges"] = json!(edges);
    assert_eq!(problems(v), vec![ProblemKind::TooManySteps(MAX_STEPS + 1)]);
}

#[test]
fn the_time_is_checked() {
    let mut v = slice();
    v["trigger"]["schedule"]["hour"] = json!(24);
    assert!(matches!(problems(v)[..], [ProblemKind::BadSchedule(_)]));
    let mut v = slice();
    v["trigger"]["days"] = json!([]);
    assert_eq!(problems(v), vec![ProblemKind::BadDays]);
    let mut v = slice();
    v["trigger"]["schedule"] = json!({"kind": "every", "secs": 3600});
    assert_eq!(problems(v), vec![ProblemKind::BadDays]);
}

#[test]
fn unknown_capabilities_are_refused() {
    let mut v = slice();
    v["steps"][0]["kind"]["capability"] = json!("mail.send");
    let p = problems(v);
    assert!(p.contains(&ProblemKind::UnknownCapability("mail.send".into())));
    // A step that refers to an unknown step's output gets no invented fields.
    assert!(
        p.iter()
            .any(|k| matches!(k, ProblemKind::UnknownField { .. }))
    );
}

#[test]
fn edges_must_name_steps() {
    let mut v = slice();
    v["edges"][1]["from"] = json!("nowhere");
    v["edges"][2]["to"] = json!("elsewhere");
    let p = problems(v);
    assert!(p.contains(&ProblemKind::EdgeFromUnknown("nowhere".into())));
    assert!(p.contains(&ProblemKind::EdgeToUnknown("elsewhere".into())));
    // An edge can't lead into the trigger.
    let mut v = slice();
    v["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "tell", "to": "trigger"}));
    assert!(problems(v).contains(&ProblemKind::EdgeToUnknown("trigger".into())));
}

#[test]
fn loops_are_refused() {
    let mut v = slice();
    v["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "tell", "to": "read"}));
    assert!(problems(v).contains(&ProblemKind::Cycle));
    let mut v = slice();
    v["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "read", "to": "read"}));
    assert!(problems(v).contains(&ProblemKind::Cycle));
}

#[test]
fn every_step_is_reached_from_the_trigger() {
    let mut v = slice();
    v["edges"].as_array_mut().unwrap().remove(0);
    let errs = validate(&parse(v), &Cat).unwrap_err();
    let unreached: Vec<_> = errs
        .iter()
        .filter(|p| p.kind == ProblemKind::Unreachable)
        .filter_map(|p| p.step.as_deref())
        .collect();
    assert_eq!(unreached.len(), 3);
}

#[test]
fn arguments_follow_the_input_schema() {
    let mut v = slice();
    v["steps"][0]["kind"]["args"] = json!({});
    assert_eq!(
        problems(v),
        vec![ProblemKind::MissingArgument("artifact_id".into())]
    );

    let mut v = slice();
    v["steps"][0]["kind"]["args"]["to"] = json!({"value": "x@example.com"});
    assert_eq!(problems(v), vec![ProblemKind::UnknownArgument("to".into())]);

    let mut v = slice();
    v["steps"][0]["kind"]["args"]["artifact_id"] = json!({"value": 7});
    assert!(matches!(&problems(v)[..], [ProblemKind::BadValue(a, _)] if a == "artifact_id"));

    let mut v = slice();
    v["steps"][0]["kind"]["args"]["artifact_id"] = json!({"value": ""});
    assert!(matches!(&problems(v)[..], [ProblemKind::BadValue(..)]));
}

#[test]
fn references_point_back_to_a_field_that_exists_with_the_right_type() {
    // A step that runs later.
    let mut v = slice();
    v["steps"][1]["kind"]["inputs"]["notes"]["ref"]["step"] = json!("tell");
    assert_eq!(
        problems(v),
        vec![ProblemKind::RefNotBefore {
            arg: "notes".into(),
            step: "tell".into()
        }]
    );
    // A step on another branch.
    let mut v = slice();
    v["edges"][2] = json!({"from": "trigger", "to": "tell"});
    assert!(problems(v).contains(&ProblemKind::RefNotBefore {
        arg: "body".into(),
        step: "summarise".into()
    }));
    // A field it doesn't give back.
    let mut v = slice();
    v["steps"][2]["kind"]["body"]["ref"]["field"] = json!("html");
    assert!(
        matches!(&problems(v)[..], [ProblemKind::UnknownField { field, .. }] if field == "html")
    );
    // The wrong type.
    let mut v = slice();
    v["steps"][2]["kind"]["body"] = json!({"ref": {"step": "read", "field": "version"}});
    assert!(matches!(
        &problems(v)[..],
        [ProblemKind::TypeMismatch { arg, .. }] if arg == "body"
    ));
    // The trigger's time can be used.
    let mut v = slice();
    v["steps"][2]["kind"]["body"] = json!({"ref": {"step": "trigger", "field": "scheduled_at"}});
    assert_eq!(validate(&parse(v), &Cat), Ok(()));
}

#[test]
fn model_and_notify_text_is_bounded() {
    let mut v = slice();
    v["steps"][1]["kind"]["instruction"] = json!("  ");
    assert_eq!(problems(v), vec![ProblemKind::BadInstruction]);
    let mut v = slice();
    v["steps"][1]["kind"]["instruction"] = json!("x".repeat(MAX_INSTRUCTION_CHARS + 1));
    assert_eq!(problems(v), vec![ProblemKind::BadInstruction]);
    let mut v = slice();
    v["steps"][2]["kind"]["title"] = json!({"value": "t".repeat(MAX_TITLE_CHARS + 1)});
    assert_eq!(problems(v), vec![ProblemKind::BadTitle]);
    let mut v = slice();
    v["steps"][2]["kind"]["title"] = json!({"value": 3});
    assert!(matches!(&problems(v)[..], [ProblemKind::BadValue(a, _)] if a == "title"));
}

#[test]
fn problems_read_as_sentences() {
    let p = Problem {
        step: Some("read".into()),
        kind: ProblemKind::MissingArgument("artifact_id".into()),
    };
    assert_eq!(p.to_string(), "Step “read”: “artifact_id” is required");
}

fn with_send(args: Value) -> Value {
    let mut v = slice();
    v["steps"].as_array_mut().unwrap().push(json!({"id": "send",
        "kind": {"type": "tool", "capability": "note.send", "args": args}}));
    v["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "summarise", "to": "send"}));
    v
}

#[test]
fn fixed_values_are_checked_through_local_refs() {
    let ok = with_send(json!({"to": {"value": "sam"}, "body": {"value": "hi"}}));
    assert_eq!(validate(&parse(ok), &Cat), Ok(()));
    let bad = with_send(json!({"to": {"value": "Sam!"}}));
    assert!(matches!(&problems(bad)[..], [ProblemKind::BadValue(a, _)] if a == "to"));
}

#[test]
fn a_reference_fills_only_an_input_that_asks_for_nothing_but_its_type() {
    let model_text = json!({"ref": {"step": "summarise", "field": "text"}});
    // A `$ref` to a plain string, a list of types, and integer into number are fine.
    let ok = with_send(json!({
        "body": model_text,
        "note": model_text,
        "anything": model_text,
        "count": {"ref": {"step": "read", "field": "version"}}
    }));
    assert_eq!(validate(&parse(ok), &Cat), Ok(()));
    // Rules that can't be shown to hold for model text: a pattern through `$ref`, an enum, an
    // enum beside a `$ref`, const, anyOf, a `false` schema, a `$ref` to a `$ref`, and a `$ref`
    // that points nowhere.
    for arg in [
        "to", "kind", "label", "code", "either", "never", "chain", "lost",
    ] {
        let bad = with_send(json!({arg: model_text}));
        assert_eq!(
            problems(bad),
            vec![ProblemKind::RefNotCheckable { arg: arg.into() }],
            "{arg}"
        );
    }
}

#[test]
fn sizes_and_counts_are_limited() {
    // Duplicate days.
    let mut v = slice();
    v["trigger"]["days"] = json!(["monday", "monday"]);
    assert_eq!(problems(v), vec![ProblemKind::BadDays]);
    // Edges.
    let mut v = slice();
    let extra = vec![json!({"from": "trigger", "to": "read"}); MAX_EDGES];
    v["edges"].as_array_mut().unwrap().extend(extra);
    assert_eq!(problems(v), vec![ProblemKind::TooManyEdges(MAX_EDGES + 3)]);
    // Inputs: how many, and their names.
    let mut v = slice();
    let many: Map<String, Value> = (0..=MAX_ARGS)
        .map(|i| (format!("i{i}"), json!({"value": 1})))
        .collect();
    v["steps"][1]["kind"]["inputs"] = Value::Object(many);
    assert_eq!(
        problems(v),
        vec![ProblemKind::TooManyArguments(MAX_ARGS + 1)]
    );
    for bad in [String::new(), "n".repeat(MAX_ARG_NAME_CHARS + 1)] {
        let mut v = slice();
        v["steps"][1]["kind"]["inputs"][bad.as_str()] = json!({"value": 1});
        assert_eq!(problems(v), vec![ProblemKind::BadArgumentName]);
        let mut v = slice();
        v["steps"][0]["kind"]["args"][bad.as_str()] = json!({"value": 1});
        assert_eq!(problems(v), vec![ProblemKind::BadArgumentName]);
    }
    // A fixed value, a notification body, and the whole flow.
    let mut v = slice();
    v["steps"][1]["kind"]["inputs"]["notes"] = json!({"value": "x".repeat(MAX_VALUE_BYTES)});
    assert_eq!(
        problems(v),
        vec![ProblemKind::ValueTooLarge("notes".into())]
    );
    let mut v = slice();
    v["steps"][2]["kind"]["body"] = json!({"value": "b".repeat(MAX_BODY_CHARS + 1)});
    assert_eq!(problems(v), vec![ProblemKind::BadBody]);
    let mut v = slice();
    let big: Map<String, Value> = (0..20)
        .map(|i| (format!("i{i}"), json!({"value": "x".repeat(15_000)})))
        .collect();
    v["steps"][1]["kind"]["inputs"] = Value::Object(big);
    assert!(matches!(problems(v)[..], [ProblemKind::FlowTooLarge(n)] if n > MAX_FLOW_BYTES));
}

#[test]
fn a_reference_is_refused_when_the_root_of_the_schema_adds_rules() {
    struct Guarded(Value);
    impl Catalogue for Guarded {
        fn capability(&self, name: &str) -> Option<Capability> {
            (name == "file.write")
                .then(|| Capability {
                    input: self.0.clone(),
                    output: json!({"type": "object", "properties": {}}),
                    tier: RiskTier::LowWrite,
                })
                .or_else(|| Cat.capability(name))
        }
    }
    let sandbox = json!({"properties": {"path": {"pattern": "^/sandbox/"}}});
    for (rule, value) in [
        ("then", sandbox.clone()),
        ("allOf", json!([sandbox])),
        (
            "patternProperties",
            json!({"^path$": {"pattern": "^/sandbox/"}}),
        ),
    ] {
        let mut input = json!({"type": "object", "properties": {"path": {"type": "string"}}});
        input[rule] = value;
        let mut v = slice();
        v["steps"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "write", "kind": {"type": "tool",
            "capability": "file.write",
            "args": {"path": {"ref": {"step": "summarise", "field": "text"}}}}}));
        v["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from": "summarise", "to": "write"}));
        let errs: Vec<_> = validate(&parse(v), &Guarded(input))
            .unwrap_err()
            .into_iter()
            .map(|p| p.kind)
            .collect();
        assert_eq!(
            errs,
            vec![ProblemKind::RefNotCheckable { arg: "path".into() }],
            "{rule}"
        );
    }
}

#[test]
fn json_over_the_size_limit_is_refused_before_parsing() {
    let text = serde_json::to_string(&slice()).unwrap();
    assert_eq!(Flow::from_json(&text).unwrap(), parse(slice()));
    let big = " ".repeat(MAX_FLOW_BYTES) + &text;
    assert_eq!(Flow::from_json(&big), Err(ParseError::TooLarge(big.len())));
    assert!(matches!(
        Flow::from_json("{\"steps\": 1}"),
        Err(ParseError::Json(_))
    ));
}

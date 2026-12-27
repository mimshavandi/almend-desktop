//! Automations (ADR-0043): a **flow** is one trigger, then a small acyclic graph of typed steps.
//!
//! This crate holds the flow model and the host's checks on it (§1, §4.3). A flow comes from a
//! model's proposal or an imported file, so nothing in it is trusted: [`validate`] returns every
//! problem it finds, in words, and a flow with any problem is never stored or run. There is no
//! repair step and no partial apply.
//!
//! The first version has the step types of the first slice: a time trigger, a `tool` step (any
//! capability the [`Catalogue`] knows), a `model` step on the chat model, and `notify`. [`store`]
//! keeps flows, versions, runs and run steps; only a [`ValidFlow`] can be stored. The runner
//! comes next.

use dn_core::capability::RiskTier;
use dn_plugin_api::{Schedule, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

pub mod store;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod tests;

/// This crate's tables, for `dn-store` to run (set name `flow`).
pub fn migrations() -> &'static [&'static str] {
    &[store::MIGRATION_1]
}

/// The most steps a flow may have (ADR-0043 §5).
pub const MAX_STEPS: usize = 50;
/// The longest step id.
pub const MAX_ID_LEN: usize = 40;
/// The longest instruction a `model` step may give.
pub const MAX_INSTRUCTION_CHARS: usize = 4000;
/// The longest notification title.
pub const MAX_TITLE_CHARS: usize = 100;
/// The longest notification body given as a fixed value.
pub const MAX_BODY_CHARS: usize = 2000;
/// The most edges a flow may have.
pub const MAX_EDGES: usize = 200;
/// The most arguments a `tool` step, or inputs a `model` step, may have.
pub const MAX_ARGS: usize = 30;
/// The longest argument or input name.
pub const MAX_ARG_NAME_CHARS: usize = 64;
/// The largest fixed value, as JSON.
pub const MAX_VALUE_BYTES: usize = 16 * 1024;
/// The largest flow, as JSON (what a version stores).
pub const MAX_FLOW_BYTES: usize = 256 * 1024;
/// The id edges and references use for the trigger. No step may take it.
pub const TRIGGER: &str = "trigger";

/// A flow: one trigger, its steps, and the edges between them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    pub trigger: Trigger,
    pub steps: Vec<Step>,
    pub edges: Vec<Edge>,
}

impl Flow {
    /// Reads a flow from JSON (a model's proposal, an imported file), refusing text over
    /// [`MAX_FLOW_BYTES`] before parsing it. The result still needs [`validate`].
    pub fn from_json(text: &str) -> Result<Self, ParseError> {
        if text.len() > MAX_FLOW_BYTES {
            return Err(ParseError::TooLarge(text.len()));
        }
        serde_json::from_str(text).map_err(|e| ParseError::Json(e.to_string()))
    }
}

/// Why [`Flow::from_json`] refused a text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("a flow can be at most {MAX_FLOW_BYTES} bytes; this one is {0}")]
    TooLarge(usize),
    #[error("this isn't a flow: {0}")]
    Json(String),
}

/// Counts the bytes of a flow's JSON without keeping them.
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What starts a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Trigger {
    /// A time, on `dn-jobs`' scheduler. `days` limits a daily time to some days of the week;
    /// absent means every day.
    Time {
        #[serde(deserialize_with = "strict_schedule")]
        schedule: Schedule,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        days: Option<Vec<Weekday>>,
    },
}

/// `dn-plugin-api`'s schedule ignores keys it doesn't know; a flow refuses them.
fn strict_schedule<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Schedule, D::Error> {
    use serde::de::Error;
    let v = Value::deserialize(d)?;
    let allowed: &[&str] = match v.get("kind").and_then(Value::as_str) {
        Some("every") => &["kind", "secs"],
        Some("daily_at") => &["kind", "hour", "minute"],
        _ => &["kind"],
    };
    if let Some(extra) = v
        .as_object()
        .and_then(|o| o.keys().find(|k| !allowed.contains(&k.as_str())))
    {
        return Err(D::Error::custom(format!(
            "unknown field `{extra}` in schedule"
        )));
    }
    Schedule::deserialize(v).map_err(D::Error::custom)
}

/// One step of a flow. Unknown keys are refused here and in [`StepKind`], so a proposal can't add
/// a field that looks like it grants something.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub kind: StepKind,
}

/// What a step does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum StepKind {
    /// Calls one capability, with arguments checked against its input schema.
    Tool {
        capability: String,
        #[serde(default)]
        args: BTreeMap<String, Arg>,
    },
    /// Asks the chat model. Its output is `{ "text": string }`.
    Model {
        instruction: String,
        #[serde(default)]
        inputs: BTreeMap<String, Arg>,
    },
    /// A notification on this device. It returns nothing.
    Notify { title: Arg, body: Arg },
}

/// An edge: `to` runs after `from`. `from` is a step id or [`TRIGGER`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub to: String,
}

/// A step's argument: a fixed value, or a field of an earlier step's output that the host fills
/// in at run time. Text is never joined into code; there is no expression language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Arg {
    Value(Value),
    Ref(Ref),
}

/// A field of an earlier step's output (or the trigger's).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ref {
    pub step: String,
    pub field: String,
}

/// What the host knows about a capability a `tool` step may call.
#[derive(Clone, Debug, PartialEq)]
pub struct Capability {
    /// JSON Schema of its arguments (an object schema).
    pub input: Value,
    /// JSON Schema of its result (an object schema).
    pub output: Value,
    pub tier: RiskTier,
}

/// The capabilities a flow may name. The app passes the tool catalogue; tests pass a map.
pub trait Catalogue {
    fn capability(&self, name: &str) -> Option<Capability>;
}

/// One thing wrong with a flow: the step it is about (none for the flow or its trigger), and
/// what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub step: Option<String>,
    pub kind: ProblemKind,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.step {
            Some(s) => write!(f, "Step “{s}”: {}", self.kind),
            None => write!(f, "{}", self.kind),
        }
    }
}

/// What is wrong, in words a person can act on.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProblemKind {
    #[error("a flow can have at most {MAX_STEPS} steps; this one has {0}")]
    TooManySteps(usize),
    #[error("a flow can be at most {MAX_FLOW_BYTES} bytes; this one is {0}")]
    FlowTooLarge(usize),
    #[error("a flow can have at most {MAX_EDGES} edges; this one has {0}")]
    TooManyEdges(usize),
    #[error("a step can have at most {MAX_ARGS} inputs; this one has {0}")]
    TooManyArguments(usize),
    #[error("an input name must be 1 to {MAX_ARG_NAME_CHARS} characters")]
    BadArgumentName,
    #[error("“{0}” is longer than {MAX_VALUE_BYTES} bytes")]
    ValueTooLarge(String),
    #[error("the message is longer than {MAX_BODY_CHARS} characters")]
    BadBody,
    #[error("a flow needs at least one step")]
    NoSteps,
    #[error(
        "a step id must be 1 to {MAX_ID_LEN} lowercase letters, digits, '-' or '_', and not “{TRIGGER}”"
    )]
    BadId,
    #[error("two steps have this id")]
    DuplicateId,
    #[error("the time is wrong: {0}")]
    BadSchedule(String),
    #[error("days of the week need a daily time, and at least one day, each named once")]
    BadDays,
    #[error("no capability is called “{0}”")]
    UnknownCapability(String),
    #[error("an edge goes from “{0}”, which isn't a step")]
    EdgeFromUnknown(String),
    #[error("an edge goes to “{0}”, which isn't a step")]
    EdgeToUnknown(String),
    #[error("the steps form a loop; a flow can't go back to an earlier step")]
    Cycle,
    #[error("nothing leads to this step from the trigger")]
    Unreachable,
    #[error("“{0}” isn't one of its inputs")]
    UnknownArgument(String),
    #[error("“{0}” is required")]
    MissingArgument(String),
    #[error("“{0}” has a value of the wrong kind: {1}")]
    BadValue(String, String),
    #[error("“{arg}” refers to “{step}”, which doesn't run before it")]
    RefNotBefore { arg: String, step: String },
    #[error("“{arg}” refers to “{field}”, which “{step}” doesn't give back")]
    UnknownField {
        arg: String,
        step: String,
        field: String,
    },
    #[error("“{arg}” has rules a reference can't be shown to meet; give it a fixed value")]
    RefNotCheckable { arg: String },
    #[error("“{arg}” needs {wanted}, but “{step}” gives {got}")]
    TypeMismatch {
        arg: String,
        step: String,
        wanted: String,
        got: String,
    },
    #[error("the instruction is empty or longer than {MAX_INSTRUCTION_CHARS} characters")]
    BadInstruction,
    #[error("the title is empty or longer than {MAX_TITLE_CHARS} characters")]
    BadTitle,
}

/// A flow that passed [`validate`]. Only this can be stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidFlow(Flow);

impl ValidFlow {
    /// Checks the flow and keeps it if it has no problem.
    pub fn new(flow: Flow, catalogue: &dyn Catalogue) -> Result<Self, Vec<Problem>> {
        validate(&flow, catalogue)?;
        Ok(Self(flow))
    }

    pub fn flow(&self) -> &Flow {
        &self.0
    }
}

/// Checks a flow against the catalogue and returns every problem, or nothing.
pub fn validate(flow: &Flow, catalogue: &dyn Catalogue) -> Result<(), Vec<Problem>> {
    let mut out = Vec::new();
    let flow_problem = |out: &mut Vec<Problem>, kind| out.push(Problem { step: None, kind });

    // Too big to look at further.
    let mut size = ByteCount(0);
    let size = serde_json::to_writer(&mut size, flow).map_or(usize::MAX, |()| size.0);
    if size > MAX_FLOW_BYTES {
        flow_problem(&mut out, ProblemKind::FlowTooLarge(size));
        return Err(out);
    }
    if flow.edges.len() > MAX_EDGES {
        flow_problem(&mut out, ProblemKind::TooManyEdges(flow.edges.len()));
        return Err(out);
    }
    if flow.steps.len() > MAX_STEPS {
        flow_problem(&mut out, ProblemKind::TooManySteps(flow.steps.len()));
        return Err(out);
    }
    if flow.steps.is_empty() {
        flow_problem(&mut out, ProblemKind::NoSteps);
    }
    let Trigger::Time { schedule, days } = &flow.trigger;
    if let Err(e) = schedule.validate() {
        flow_problem(&mut out, ProblemKind::BadSchedule(e.to_string()));
    }
    if let Some(days) = days
        && (days.is_empty()
            || days.iter().collect::<HashSet<_>>().len() != days.len()
            || !matches!(schedule, Schedule::DailyAt { .. }))
    {
        flow_problem(&mut out, ProblemKind::BadDays);
    }

    // Ids, and the output schema of everything that can be referred to.
    let mut outputs: HashMap<&str, Value> = HashMap::from([(TRIGGER, trigger_output())]);
    let mut seen = HashSet::new();
    let mut inputs: Vec<(&Step, Option<Value>)> = Vec::new();
    for step in &flow.steps {
        let at = |kind| Problem {
            step: Some(step.id.clone()),
            kind,
        };
        if !good_id(&step.id) {
            out.push(at(ProblemKind::BadId));
        } else if !seen.insert(step.id.as_str()) {
            out.push(at(ProblemKind::DuplicateId));
        }
        let (input, output) = match &step.kind {
            StepKind::Tool { capability, .. } => match catalogue.capability(capability) {
                Some(c) => (Some(c.input), c.output),
                None => {
                    out.push(at(ProblemKind::UnknownCapability(capability.clone())));
                    (None, json!({}))
                }
            },
            StepKind::Model { .. } => (None, model_output()),
            StepKind::Notify { .. } => (Some(notify_input()), json!({})),
        };
        outputs.entry(step.id.as_str()).or_insert(output);
        inputs.push((step, input));
    }

    // Edges, loops and reachability.
    let ids: HashSet<&str> = flow.steps.iter().map(|s| s.id.as_str()).collect();
    let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in &flow.edges {
        let from_ok = e.from == TRIGGER || ids.contains(e.from.as_str());
        let to_ok = ids.contains(e.to.as_str());
        if !from_ok {
            flow_problem(&mut out, ProblemKind::EdgeFromUnknown(e.from.clone()));
        }
        if !to_ok {
            flow_problem(&mut out, ProblemKind::EdgeToUnknown(e.to.clone()));
        }
        if from_ok && to_ok {
            next.entry(e.from.as_str()).or_default().push(e.to.as_str());
        }
    }
    let Some(order) = topological(&ids, &next) else {
        flow_problem(&mut out, ProblemKind::Cycle);
        return Err(out);
    };
    let before = ancestors(&order, &next);
    for step in &flow.steps {
        if !before
            .get(step.id.as_str())
            .is_some_and(|a| a.contains(TRIGGER))
        {
            out.push(Problem {
                step: Some(step.id.clone()),
                kind: ProblemKind::Unreachable,
            });
        }
    }

    // Arguments.
    for (step, input) in inputs {
        let earlier = before.get(step.id.as_str()).cloned().unwrap_or_default();
        let mut check = Args {
            step: &step.id,
            earlier: &earlier,
            outputs: &outputs,
            out: &mut out,
        };
        match &step.kind {
            StepKind::Tool { args, .. } => {
                if check.names(args)
                    && let Some(schema) = input
                {
                    check.against(args, &schema);
                }
            }
            StepKind::Model {
                instruction,
                inputs,
            } => {
                let n = instruction.trim().chars().count();
                if n == 0 || instruction.chars().count() > MAX_INSTRUCTION_CHARS {
                    check.problem(ProblemKind::BadInstruction);
                }
                if check.names(inputs) {
                    for (name, arg) in inputs {
                        check.one(name, arg, &json!({}));
                    }
                }
            }
            StepKind::Notify { title, body } => {
                if let Arg::Value(Value::String(t)) = title {
                    let n = t.trim().chars().count();
                    if n == 0 || t.chars().count() > MAX_TITLE_CHARS {
                        check.problem(ProblemKind::BadTitle);
                    }
                }
                if let Arg::Value(Value::String(b)) = body
                    && b.chars().count() > MAX_BODY_CHARS
                {
                    check.problem(ProblemKind::BadBody);
                }
                let args = BTreeMap::from([
                    ("title".to_owned(), title.clone()),
                    ("body".to_owned(), body.clone()),
                ]);
                check.against(&args, &input.unwrap_or_default());
            }
        }
    }

    if out.is_empty() { Ok(()) } else { Err(out) }
}

/// The trigger's output: when the run was due, as an RFC 3339 time.
fn trigger_output() -> Value {
    json!({"type": "object", "properties": {"scheduled_at": {"type": "string"}}, "required": ["scheduled_at"]})
}

fn model_output() -> Value {
    json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]})
}

fn notify_input() -> Value {
    json!({
        "type": "object",
        "properties": {"title": {"type": "string"}, "body": {"type": "string"}},
        "required": ["title", "body"],
        "additionalProperties": false
    })
}

fn good_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id != TRIGGER
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The steps in run order from the trigger, or `None` if there is a loop.
fn topological<'a>(
    ids: &HashSet<&'a str>,
    next: &HashMap<&'a str, Vec<&'a str>>,
) -> Option<Vec<&'a str>> {
    let mut indegree: HashMap<&str, usize> = ids.iter().map(|&i| (i, 0)).collect();
    indegree.insert(TRIGGER, 0);
    for tos in next.values() {
        for &t in tos {
            *indegree.entry(t).or_default() += 1;
        }
    }
    let mut ready: VecDeque<&str> = indegree
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(&i, _)| i)
        .collect();
    let mut order = Vec::with_capacity(indegree.len());
    while let Some(n) = ready.pop_front() {
        order.push(n);
        for &t in next.get(n).into_iter().flatten() {
            let d = indegree.get_mut(t)?;
            *d -= 1;
            if *d == 0 {
                ready.push_back(t);
            }
        }
    }
    (order.len() == indegree.len()).then_some(order)
}

/// For each node, every node that runs before it on some path from the trigger.
fn ancestors<'a>(
    order: &[&'a str],
    next: &HashMap<&'a str, Vec<&'a str>>,
) -> HashMap<&'a str, BTreeSet<&'a str>> {
    let mut before: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for &n in order {
        let mine = before.get(n).cloned().unwrap_or_default();
        for &t in next.get(n).into_iter().flatten() {
            let theirs = before.entry(t).or_default();
            theirs.insert(n);
            theirs.extend(mine.iter().copied());
        }
    }
    before
}

/// Keywords that describe a value without restricting it.
const ANNOTATIONS: &[&str] = &["title", "description", "examples", "default", "$comment"];

/// A property's schema with its root's definitions, so a local `$ref` still resolves when the
/// property is checked on its own.
fn with_defs(prop: &Value, root: &Value) -> Value {
    let mut p = prop.clone();
    if let Some(o) = p.as_object_mut() {
        for key in ["$defs", "definitions"] {
            if let Some(d) = root.get(key) {
                o.entry(key).or_insert_with(|| d.clone());
            }
        }
    }
    p
}

/// The keywords of an input's schema that a reference must meet, with a local `$ref` followed
/// once. `None` when that can't be shown: a `$ref` with other rules beside it, one that points
/// nowhere, or a schema that is neither an object nor `true`.
fn resolve(schema: &Value) -> Option<Map<String, Value>> {
    const BESIDE_REF: &[&str] = &["$ref", "$defs", "definitions"];
    let rules = |v: &Value| match v {
        Value::Bool(true) => Some(Map::new()),
        Value::Object(o) => {
            let mut o = o.clone();
            o.remove("$defs");
            o.remove("definitions");
            Some(o)
        }
        _ => None,
    };
    let Some(r) = schema.get("$ref") else {
        return rules(schema);
    };
    let o = schema.as_object()?;
    if o.keys()
        .any(|k| !ANNOTATIONS.contains(&k.as_str()) && !BESIDE_REF.contains(&k.as_str()))
    {
        return None;
    }
    let target = schema.pointer(r.as_str()?.strip_prefix('#')?)?;
    // A `$ref` in the target is left as a rule, so it isn't checkable either.
    rules(target)
}

/// Whether a field of type `got` can fill an input whose `type` is `wanted`.
fn type_fits(wanted: &Value, got: &str) -> bool {
    let fits = |w: &str| w == got || (w == "number" && got == "integer");
    match wanted {
        Value::String(w) => fits(w),
        Value::Array(ws) => ws.iter().filter_map(Value::as_str).any(fits),
        _ => false,
    }
}

/// Checks one step's arguments.
struct Args<'a, 'b> {
    step: &'a str,
    earlier: &'a BTreeSet<&'b str>,
    outputs: &'a HashMap<&'b str, Value>,
    out: &'a mut Vec<Problem>,
}

impl Args<'_, '_> {
    fn problem(&mut self, kind: ProblemKind) {
        self.out.push(Problem {
            step: Some(self.step.to_owned()),
            kind,
        });
    }

    /// Every argument against an object schema: no unknown ones, every required one given.
    fn against(&mut self, args: &BTreeMap<String, Arg>, schema: &Value) {
        let empty = Map::new();
        let props = schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        // Keywords at the root (allOf, if/then, patternProperties ...) can restrict a property
        // beyond its own schema, so then no reference can be shown to meet it.
        const PLAIN_ROOT: &[&str] = &[
            "type",
            "properties",
            "required",
            "additionalProperties",
            "$defs",
            "definitions",
            "$schema",
        ];
        let plain_root = schema.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| PLAIN_ROOT.contains(&k.as_str()) || ANNOTATIONS.contains(&k.as_str()))
        });
        for (name, arg) in args {
            match props.get(name) {
                Some(_) if !plain_root && matches!(arg, Arg::Ref(_)) => {
                    self.problem(ProblemKind::RefNotCheckable { arg: name.clone() })
                }
                Some(p) => self.one(name, arg, &with_defs(p, schema)),
                None => self.problem(ProblemKind::UnknownArgument(name.clone())),
            }
        }
        let required = schema.get("required").and_then(Value::as_array);
        for name in required.into_iter().flatten().filter_map(Value::as_str) {
            if !args.contains_key(name) {
                self.problem(ProblemKind::MissingArgument(name.to_owned()));
            }
        }
    }

    /// Whether a step's arguments are few enough and have names of a good length; says why not.
    fn names(&mut self, args: &BTreeMap<String, Arg>) -> bool {
        if args.len() > MAX_ARGS {
            self.problem(ProblemKind::TooManyArguments(args.len()));
            return false;
        }
        let bad = |n: &String| n.is_empty() || n.chars().count() > MAX_ARG_NAME_CHARS;
        if args.keys().any(bad) {
            self.problem(ProblemKind::BadArgumentName);
            return false;
        }
        true
    }

    /// One argument against its property schema.
    fn one(&mut self, name: &str, arg: &Arg, schema: &Value) {
        if let Arg::Value(v) = arg
            && serde_json::to_vec(v).map_or(usize::MAX, |b| b.len()) > MAX_VALUE_BYTES
        {
            self.problem(ProblemKind::ValueTooLarge(name.to_owned()));
            return;
        }
        match arg {
            Arg::Value(v) => match jsonschema::validator_for(schema) {
                Ok(validator) => {
                    if let Some(e) = validator.iter_errors(v).next() {
                        self.problem(ProblemKind::BadValue(name.to_owned(), e.to_string()));
                    }
                }
                Err(e) => self.problem(ProblemKind::BadValue(name.to_owned(), e.to_string())),
            },
            Arg::Ref(r) => {
                if !self.earlier.contains(r.step.as_str()) {
                    self.problem(ProblemKind::RefNotBefore {
                        arg: name.to_owned(),
                        step: r.step.clone(),
                    });
                    return;
                }
                let field = self
                    .outputs
                    .get(r.step.as_str())
                    .and_then(|o| o.get("properties"))
                    .and_then(|p| p.get(&r.field));
                let Some(field) = field else {
                    self.problem(ProblemKind::UnknownField {
                        arg: name.to_owned(),
                        step: r.step.clone(),
                        field: r.field.clone(),
                    });
                    return;
                };
                // Fail closed: a reference is accepted only where the input asks for nothing
                // but a type (or nothing at all), and the field gives that type.
                let Some(target) = resolve(schema) else {
                    self.problem(ProblemKind::RefNotCheckable {
                        arg: name.to_owned(),
                    });
                    return;
                };
                let rules: Vec<&String> = target
                    .keys()
                    .filter(|k| !ANNOTATIONS.contains(&k.as_str()))
                    .collect();
                let got = field.get("type").and_then(Value::as_str).unwrap_or("");
                match (&rules[..], target.get("type")) {
                    ([], _) => {}
                    ([k], Some(wanted)) if k.as_str() == "type" => {
                        if !type_fits(wanted, got) {
                            self.problem(ProblemKind::TypeMismatch {
                                arg: name.to_owned(),
                                step: r.step.clone(),
                                wanted: wanted.to_string(),
                                got: field
                                    .get("type")
                                    .map_or("any type".into(), Value::to_string),
                            });
                        }
                    }
                    _ => self.problem(ProblemKind::RefNotCheckable {
                        arg: name.to_owned(),
                    }),
                }
            }
        }
    }
}

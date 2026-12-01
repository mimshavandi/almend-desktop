//! The definitions' interchange form: one YAML document per project, in the shape of Apache
//! Ossie (incubating; core spec 0.3.0.dev0, a draft). It uses Ossie's `datasets`, `fields`,
//! dataset `metrics`, `relationships` (`from`, `to`, `from_columns`, `to_columns`),
//! `description` and `ai_context.synonyms`, and adds `format`, `id`, `term`, `terms`,
//! `aggregate`, `status`, `set_by`, `set_at`, `source` and `versions`
//! (docs/design/data-definitions.md).
//!
//! [`write`] turns a project's definitions into the document; [`read`] turns a document back
//! into definitions, checking each as an edit is checked. A document with an unknown key, a
//! wrong `format`, or past a limit is refused whole.

use super::{
    Body, ColumnRef, Definition, Invalid, MAX_DEFINITIONS, MAX_VERSIONS, MetricQuery, SetBy,
    Source, Status, Target,
};
use dn_core::Id;
use serde::{Deserialize, Serialize};

/// The `format` of this document.
pub const FORMAT: &str = "almend-definitions/1";
/// Most bytes of a document.
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Doc {
    format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    datasets: Vec<Dataset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    relationships: Vec<Relationship>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    terms: Vec<TermEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dataset {
    /// The project file's name.
    name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<FieldEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    metrics: Vec<MetricEntry>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AiContext {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    synonyms: Vec<String>,
}

impl AiContext {
    fn of(synonyms: &[String]) -> Option<Self> {
        (!synonyms.is_empty()).then(|| AiContext {
            synonyms: synonyms.to_vec(),
        })
    }
}

/// A term tied to a column: an Ossie field (the column) with the term it means.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldEntry {
    id: Id,
    /// The column.
    name: String,
    term: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_context: Option<AiContext>,
    status: Status,
    set_by: SetBy,
    set_at: String,
    source: Source,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricEntry {
    id: Id,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_context: Option<AiContext>,
    aggregate: MetricQuery,
    status: Status,
    set_by: SetBy,
    set_at: String,
    source: Source,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Relationship {
    id: Id,
    name: String,
    from: String,
    to: String,
    from_columns: Vec<String>,
    to_columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_context: Option<AiContext>,
    status: Status,
    set_by: SetBy,
    set_at: String,
    source: Source,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
}

/// A term not tied to one column.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TermEntry {
    id: Id,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_context: Option<AiContext>,
    status: Status,
    set_by: SetBy,
    set_at: String,
    source: Source,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
}

/// An earlier version, in the same words as the definitions themselves.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    synonyms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    target: Target,
    status: Status,
    set_by: SetBy,
    set_at: String,
    source: Source,
}

fn time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| t.to_string())
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

fn parse_time(s: &str) -> Result<i64, Invalid> {
    s.parse::<jiff::Timestamp>()
        .map(|t| t.as_millisecond())
        .map_err(|_| Invalid(format!("\"{s}\" isn't a time like 2026-12-01T09:30:00Z.")))
}

fn version(b: &Body) -> Version {
    Version {
        name: b.name.clone(),
        synonyms: b.synonyms.clone(),
        description: b.description.clone(),
        target: b.target.clone(),
        status: b.status,
        set_by: b.set_by,
        set_at: time(b.set_at_ms),
        source: b.source.clone(),
    }
}

fn unversion(v: Version) -> Result<Body, Invalid> {
    Ok(Body {
        name: v.name,
        synonyms: v.synonyms,
        description: v.description,
        target: v.target,
        status: v.status,
        set_by: v.set_by,
        set_at_ms: parse_time(&v.set_at)?,
        source: v.source,
    })
}

/// The document for a project's definitions. `name` is the project's name, kept for the
/// reader; it isn't read back.
pub fn write(name: &str, defs: &[Definition]) -> String {
    let mut doc = Doc {
        format: FORMAT.into(),
        name: Some(name.to_owned()),
        ..Doc::default()
    };
    let mut sorted: Vec<&Definition> = defs.iter().collect();
    sorted.sort_by_key(|d| d.body.name.to_lowercase());
    let dataset = |doc: &mut Doc, file: &str| -> usize {
        if let Some(i) = doc
            .datasets
            .iter()
            .position(|d| d.name.eq_ignore_ascii_case(file))
        {
            return i;
        }
        doc.datasets.push(Dataset {
            name: file.to_owned(),
            fields: vec![],
            metrics: vec![],
        });
        doc.datasets.len() - 1
    };
    for d in sorted {
        let b = &d.body;
        let versions: Vec<Version> = d.versions.iter().map(version).collect();
        match &b.target {
            Target::Term { column: Some(c) } => {
                let i = dataset(&mut doc, &c.file);
                doc.datasets[i].fields.push(FieldEntry {
                    id: d.id,
                    name: c.column.clone(),
                    term: b.name.clone(),
                    description: b.description.clone(),
                    ai_context: AiContext::of(&b.synonyms),
                    status: b.status,
                    set_by: b.set_by,
                    set_at: time(b.set_at_ms),
                    source: b.source.clone(),
                    versions,
                });
            }
            Target::Term { column: None } => doc.terms.push(TermEntry {
                id: d.id,
                name: b.name.clone(),
                description: b.description.clone(),
                ai_context: AiContext::of(&b.synonyms),
                status: b.status,
                set_by: b.set_by,
                set_at: time(b.set_at_ms),
                source: b.source.clone(),
                versions,
            }),
            Target::Metric { file, query } => {
                let i = dataset(&mut doc, file);
                doc.datasets[i].metrics.push(MetricEntry {
                    id: d.id,
                    name: b.name.clone(),
                    description: b.description.clone(),
                    ai_context: AiContext::of(&b.synonyms),
                    aggregate: query.clone(),
                    status: b.status,
                    set_by: b.set_by,
                    set_at: time(b.set_at_ms),
                    source: b.source.clone(),
                    versions,
                });
            }
            Target::Join { from, to } => doc.relationships.push(Relationship {
                id: d.id,
                name: b.name.clone(),
                from: from.file.clone(),
                to: to.file.clone(),
                from_columns: vec![from.column.clone()],
                to_columns: vec![to.column.clone()],
                description: b.description.clone(),
                ai_context: AiContext::of(&b.synonyms),
                status: b.status,
                set_by: b.set_by,
                set_at: time(b.set_at_ms),
                source: b.source.clone(),
                versions,
            }),
        }
    }
    doc.datasets.sort_by_key(|d| d.name.to_lowercase());
    serde_yaml_ng::to_string(&doc).expect("definitions always serialise")
}

/// Refuses `&anchor` and `*alias` tokens where YAML reads them: at the start of a value
/// (after `: `, `- `, `[`, `{` or `,`, or at the start of a line). Characters inside quoted
/// text aren't tokens; the writer quotes any value that starts with one.
fn refuse_anchor_tokens(text: &str) -> Result<(), Invalid> {
    for line in text.lines() {
        let mut quote: Option<char> = None;
        let mut prev = ' ';
        let mut at_value = true;
        // Inside `[…]` or `{…}`, where a comma starts the next value; in block style a
        // comma is plain text ("salt, & pepper").
        let mut flow = 0usize;
        for c in line.trim_start().chars() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '#' && prev == ' ' => break,
                None if (c == '"' || c == '\'') && at_value => quote = Some(c),
                None if (c == '&' || c == '*') && at_value => {
                    return Err(Invalid(
                        "The definitions file uses anchors or aliases, which aren't allowed."
                            .into(),
                    ));
                }
                None => {}
            }
            if quote.is_none() {
                match c {
                    '[' | '{' if at_value || flow > 0 => flow += 1,
                    ']' | '}' => flow = flow.saturating_sub(1),
                    _ => {}
                }
                at_value = match c {
                    ' ' => {
                        at_value
                            || matches!(prev, ':' | '-')
                            || (flow > 0 && matches!(prev, '[' | '{' | ','))
                    }
                    '[' | '{' | ',' => flow > 0,
                    _ => false,
                };
            }
            prev = c;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn def(
    id: Id,
    name: String,
    description: Option<String>,
    ai: Option<AiContext>,
    target: Target,
    status: Status,
    set_by: SetBy,
    set_at: &str,
    source: Source,
    versions: Vec<Version>,
) -> Result<Definition, Invalid> {
    if versions.len() > MAX_VERSIONS {
        return Err(Invalid(format!(
            "\"{name}\" has more than {MAX_VERSIONS} earlier versions."
        )));
    }
    let body = Body {
        name,
        synonyms: ai.map(|a| a.synonyms).unwrap_or_default(),
        description,
        target,
        status,
        set_by,
        set_at_ms: parse_time(set_at)?,
        source,
    }
    .cleaned()?;
    let versions = versions
        .into_iter()
        .map(|v| unversion(v).and_then(|b| b.cleaned()))
        .collect::<Result<_, _>>()?;
    Ok(Definition { id, body, versions })
}

/// Counts a document's nodes and the bytes of its strings without building anything: strings
/// come borrowed from the parser, so an alias replayed many times costs only time, and the
/// walk stops at the limit.
struct Walk<'a> {
    nodes: &'a std::cell::Cell<usize>,
    bytes: &'a std::cell::Cell<usize>,
    limit: usize,
}

impl Walk<'_> {
    fn count(&self, bytes: usize) -> Result<(), String> {
        self.nodes.set(self.nodes.get() + 1);
        self.bytes.set(self.bytes.get() + bytes);
        if self.nodes.get() > self.limit || self.bytes.get() > self.limit {
            return Err("too big".into());
        }
        Ok(())
    }
}

impl<'de> serde::de::DeserializeSeed<'de> for Walk<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for Walk<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a definitions document")
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<(), E> {
        self.count(v.len()).map_err(E::custom)
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_none<E: serde::de::Error>(self) -> Result<(), E> {
        self.count(1).map_err(E::custom)
    }
    fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        self.count(1).map_err(serde::de::Error::custom)?;
        while seq.next_element_seed(Walk { ..self })?.is_some() {}
        Ok(())
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.count(1).map_err(serde::de::Error::custom)?;
        while map.next_key_seed(Walk { ..self })?.is_some() {
            map.next_value_seed(Walk { ..self })?;
        }
        Ok(())
    }
    fn visit_enum<A: serde::de::EnumAccess<'de>>(self, _: A) -> Result<(), A::Error> {
        Err(serde::de::Error::custom("tags aren't allowed"))
    }
}

/// Refuses anchors and aliases (and tags): a document without them can't hold more nodes
/// or string bytes than its own text, so one that does is reusing parts of itself. This
/// runs before anything is built, so an alias bomb is stopped after a bounded walk.
fn plain_yaml(text: &str) -> Result<(), Invalid> {
    use serde::de::DeserializeSeed;
    let (nodes, bytes) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let walk = Walk {
        nodes: &nodes,
        bytes: &bytes,
        limit: text.len(),
    };
    let de = serde_yaml_ng::Deserializer::from_str(text);
    walk.deserialize(de).map_err(|e| {
        if nodes.get() > text.len() || bytes.get() > text.len() {
            Invalid("The definitions file uses anchors or aliases, which aren't allowed.".into())
        } else {
            Invalid(format!("The definitions file can't be read: {e}"))
        }
    })
}

/// The definitions of a file the person imports (`file` is its name), all as **drafts**: a
/// file's contents can't confirm a definition. Each gets a new id, `source: imported` with
/// the file and the time, and no earlier versions; what the file claims about its status,
/// who set it, where it came from and its history is dropped. The person confirms each one.
pub fn import(text: &str, file: &str, now_ms: i64) -> Result<Vec<Definition>, Invalid> {
    let file = file.trim();
    parse(text)?
        .into_iter()
        .map(|d| {
            let body = Body {
                status: Status::Draft,
                set_by: SetBy::Person,
                set_at_ms: now_ms,
                source: Source::Imported {
                    file: file.to_owned(),
                    at_ms: now_ms,
                },
                ..d.body
            }
            .cleaned()?;
            Ok(Definition {
                id: Id::new(),
                body,
                versions: vec![],
            })
        })
        .collect()
}

/// The definitions in a document exactly as it states them, each checked as an edit is
/// ([`Body::cleaned`]). Only for reading back what this app wrote (tests); an import goes
/// through [`import`], which never keeps a file's claims. The text is untrusted: it's
/// size-checked before parsing, anchors, aliases and tags are refused, and an unknown key
/// anywhere refuses the whole document.
pub(crate) fn parse(text: &str) -> Result<Vec<Definition>, Invalid> {
    if text.len() > MAX_BYTES {
        return Err(Invalid(format!(
            "The definitions file is larger than {} KiB.",
            MAX_BYTES / 1024
        )));
    }
    plain_yaml(text)?;
    if text.contains("&") || text.contains("*") {
        // Anchors and aliases that don't grow the document (an alias of an empty value) are
        // still refused: only quoted text may hold these characters.
        refuse_anchor_tokens(text)?;
    }
    let doc: Doc = serde_yaml_ng::from_str(text)
        .map_err(|e| Invalid(format!("The definitions file can't be read: {e}")))?;
    if doc.format != FORMAT {
        return Err(Invalid(format!(
            "The definitions file's format is \"{}\"; this reads \"{FORMAT}\".",
            doc.format
        )));
    }
    let mut out = Vec::new();
    for ds in doc.datasets {
        for f in ds.fields {
            out.push(def(
                f.id,
                f.term,
                f.description,
                f.ai_context,
                Target::Term {
                    column: Some(ColumnRef {
                        file: ds.name.clone(),
                        column: f.name,
                    }),
                },
                f.status,
                f.set_by,
                &f.set_at,
                f.source,
                f.versions,
            )?);
        }
        for m in ds.metrics {
            out.push(def(
                m.id,
                m.name,
                m.description,
                m.ai_context,
                Target::Metric {
                    file: ds.name.clone(),
                    query: m.aggregate,
                },
                m.status,
                m.set_by,
                &m.set_at,
                m.source,
                m.versions,
            )?);
        }
    }
    for r in doc.relationships {
        let ([from_col], [to_col]) = (r.from_columns.as_slice(), r.to_columns.as_slice()) else {
            return Err(Invalid(format!(
                "The join \"{}\" must name one column on each side.",
                r.name
            )));
        };
        out.push(def(
            r.id,
            r.name.clone(),
            r.description,
            r.ai_context,
            Target::Join {
                from: ColumnRef {
                    file: r.from,
                    column: from_col.clone(),
                },
                to: ColumnRef {
                    file: r.to,
                    column: to_col.clone(),
                },
            },
            r.status,
            r.set_by,
            &r.set_at,
            r.source,
            r.versions,
        )?);
    }
    for t in doc.terms {
        out.push(def(
            t.id,
            t.name,
            t.description,
            t.ai_context,
            Target::Term { column: None },
            t.status,
            t.set_by,
            &t.set_at,
            t.source,
            t.versions,
        )?);
    }
    if out.len() > MAX_DEFINITIONS {
        return Err(Invalid(format!(
            "The definitions file has more than {MAX_DEFINITIONS} definitions."
        )));
    }
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for d in &out {
        if !ids.insert(d.id) {
            return Err(Invalid("Two definitions share an id.".into()));
        }
        if !names.insert(d.body.name.to_lowercase()) {
            return Err(Invalid(format!(
                "Two definitions are called \"{}\".",
                d.body.name
            )));
        }
    }
    Ok(out)
}

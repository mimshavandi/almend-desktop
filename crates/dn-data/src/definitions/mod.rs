//! A project's data definitions: what its words and figures mean (docs/design/data-definitions.md).
//!
//! - A **term** names a word, its synonyms and meaning, and optionally the column it means.
//! - A **metric** is a named figure written as the query [`crate::aggregate`] runs (an
//!   operation, a number column and filters): never SQL, never arithmetic by the model.
//! - A **join** says which column of one file matches which column of another.
//!
//! Each is `draft` or `confirmed`, with who set it, when, where it came from, and its
//! earlier versions. **Only the person** adds, edits or confirms one: nothing in this module
//! takes a definition from a file's contents or from a model. The app saves what the person
//! chose, through [`store`]; [`yaml`] is the interchange form. An imported file's
//! definitions always arrive as drafts ([`yaml::import`]), for the person to confirm.

pub mod store;
pub mod yaml;

use crate::aggregate::{Filter, FilterOp, Op, Query};
use crate::profile::{ColumnType, listed, q};
use dn_core::Id;
use serde::{Deserialize, Serialize};

/// Most definitions in one project.
pub const MAX_DEFINITIONS: usize = 500;
/// Most synonyms of one definition.
pub const MAX_SYNONYMS: usize = 64;
/// Most filters of one metric.
pub const MAX_FILTERS: usize = 20;
/// Most earlier versions kept per definition; the oldest goes.
pub const MAX_VERSIONS: usize = 32;
/// Most characters of a name, a synonym, a file or column name, or a filter value.
pub const MAX_NAME: usize = 120;
/// Most characters of a meaning or a quoted message.
pub const MAX_TEXT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Saved, not yet confirmed: chats may use it and must say "draft".
    Draft,
    /// The person said it's right: chats use it as written.
    Confirmed,
}

/// Who set a definition. Only the person, in this step; team sharing adds members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetBy {
    Person,
}

/// Where a definition came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    /// Added or edited by the person on the project's page.
    Added,
    /// Saved from a suggestion after the person corrected an answer: the chat, the person's
    /// message and the words of it the suggestion quoted.
    Correction {
        conversation: Id,
        message: Id,
        quote: String,
    },
    /// From a definitions file the person imported, at `at_ms`. An import always lands as a
    /// draft: a file's contents can never confirm a definition, so what the file says about
    /// status, who set it and where it came from is dropped ([`yaml::import`]).
    Imported { file: String, at_ms: i64 },
}

/// A column of one of the project's files, by the file's name and the column's header.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnRef {
    pub file: String,
    pub column: String,
}

/// A metric's query: exactly what `data_aggregate` runs, without grouping (a question
/// groups; a definition doesn't).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricQuery {
    pub op: Op,
    /// The number column; none to count rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Term {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<ColumnRef>,
    },
    Metric {
        file: String,
        query: MetricQuery,
    },
    Join {
        from: ColumnRef,
        to: ColumnRef,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Term,
    Metric,
    Join,
}

impl Target {
    pub fn kind(&self) -> Kind {
        match self {
            Target::Term { .. } => Kind::Term,
            Target::Metric { .. } => Kind::Metric,
            Target::Join { .. } => Kind::Join,
        }
    }

    /// The files it refers to.
    pub fn files(&self) -> Vec<&str> {
        match self {
            Target::Term { column } => column.iter().map(|c| c.file.as_str()).collect(),
            Target::Metric { file, .. } => vec![file.as_str()],
            Target::Join { from, to } => vec![from.file.as_str(), to.file.as_str()],
        }
    }
}

/// A definition as it is now, or as it was (a version).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub synonyms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub target: Target,
    pub status: Status,
    pub set_by: SetBy,
    /// When it was set, in milliseconds since 1970 (UTC).
    pub set_at_ms: i64,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    pub id: Id,
    #[serde(flatten)]
    pub body: Body,
    /// Earlier versions, newest first, at most [`MAX_VERSIONS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Body>,
}

/// Why a definition can't be saved: a message for the person (or, for a suggestion, the
/// model) that says what to change.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Invalid(pub String);

/// Unicode's Format characters (General Category Cf): bidi controls, zero-width characters,
/// the soft hyphen, tag characters and the rest. The same set as the tool-text cleaner.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}'
        | '\u{0890}'..='\u{0891}' | '\u{08E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
        | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

/// `s` on one line, without control or Format characters, trimmed. Too long is refused,
/// not cut: `what` names the field in the message.
fn clean(s: &str, max: usize, what: &str) -> Result<String, Invalid> {
    let out: String = s
        .chars()
        .map(|c| {
            if c == '\n' || c == '\t' || c == '\r' {
                ' '
            } else {
                c
            }
        })
        .filter(|&c| !(c.is_control() || is_format(c)))
        .collect();
    let out = out.trim().to_owned();
    if out.chars().count() > max {
        return Err(Invalid(format!(
            "{what} is too long: at most {max} characters."
        )));
    }
    Ok(out)
}

fn required(s: &str, max: usize, what: &str) -> Result<String, Invalid> {
    let out = clean(s, max, what)?;
    if out.is_empty() {
        return Err(Invalid(format!("{what} can't be empty.")));
    }
    Ok(out)
}

fn clean_ref(c: &ColumnRef) -> Result<ColumnRef, Invalid> {
    Ok(ColumnRef {
        file: required(&c.file, MAX_NAME * 2, "A file name")?,
        column: required(&c.column, MAX_NAME * 2, "A column name")?,
    })
}

impl Body {
    /// The body with every text cleaned, or why it can't be saved: an empty or too long
    /// field, too many synonyms or filters, or a metric without the column its operation
    /// needs. Whether its files and columns exist is [`Fit`]'s job.
    pub fn cleaned(&self) -> Result<Body, Invalid> {
        let name = required(&self.name, MAX_NAME, "The name")?;
        if self.synonyms.len() > MAX_SYNONYMS {
            return Err(Invalid(format!("At most {MAX_SYNONYMS} synonyms.")));
        }
        let mut synonyms = Vec::with_capacity(self.synonyms.len());
        for s in &self.synonyms {
            let s = clean(s, MAX_NAME, "A synonym")?;
            if !s.is_empty() && !synonyms.iter().any(|x: &String| x.eq_ignore_ascii_case(&s)) {
                synonyms.push(s);
            }
        }
        let description = match &self.description {
            Some(d) => Some(clean(d, MAX_TEXT, "The meaning")?).filter(|d| !d.is_empty()),
            None => None,
        };
        let target = match &self.target {
            Target::Term { column } => Target::Term {
                column: column.as_ref().map(clean_ref).transpose()?,
            },
            Target::Metric { file, query } => {
                if query.filters.len() > MAX_FILTERS {
                    return Err(Invalid(format!("At most {MAX_FILTERS} conditions.")));
                }
                let measure = query
                    .measure
                    .as_deref()
                    .map(|m| required(m, MAX_NAME * 2, "The column"))
                    .transpose()?;
                if measure.is_none() && query.op != Op::Count {
                    return Err(Invalid(format!(
                        "{} needs a number column; only a count of rows doesn't.",
                        op_word(query.op)
                    )));
                }
                let filters = query
                    .filters
                    .iter()
                    .map(|f| {
                        Ok(Filter {
                            column: required(&f.column, MAX_NAME * 2, "A condition's column")?,
                            op: f.op,
                            value: required(&f.value, MAX_NAME, "A condition's value")?,
                        })
                    })
                    .collect::<Result<_, Invalid>>()?;
                Target::Metric {
                    file: required(file, MAX_NAME * 2, "The file")?,
                    query: MetricQuery {
                        op: query.op,
                        measure,
                        filters,
                    },
                }
            }
            Target::Join { from, to } => {
                let (from, to) = (clean_ref(from)?, clean_ref(to)?);
                if from.file.eq_ignore_ascii_case(&to.file) {
                    return Err(Invalid("A join is between two different files.".into()));
                }
                Target::Join { from, to }
            }
        };
        let source = match &self.source {
            Source::Added => Source::Added,
            Source::Imported { file, at_ms } => Source::Imported {
                file: required(file, MAX_NAME * 2, "The imported file's name")?,
                at_ms: *at_ms,
            },
            Source::Correction {
                conversation,
                message,
                quote,
            } => Source::Correction {
                conversation: *conversation,
                message: *message,
                quote: required(quote, MAX_TEXT, "The quoted message")?,
            },
        };
        Ok(Body {
            name,
            synonyms,
            description,
            target,
            status: self.status,
            set_by: self.set_by,
            set_at_ms: self.set_at_ms,
            source,
        })
    }

    /// The definition in plain words, as the project's page and the fact sheet show it:
    /// "Sum of amount in orders.csv, where status is not refund".
    pub fn words(&self) -> String {
        match &self.target {
            Target::Term { column } => {
                let mut parts = Vec::new();
                if !self.synonyms.is_empty() {
                    parts.push(format!("also {}", self.synonyms.join(", ")));
                }
                if let Some(c) = column {
                    parts.push(format!("the {} column in {}", c.column, c.file));
                }
                if parts.is_empty() {
                    self.description.clone().unwrap_or_default()
                } else {
                    parts.join("; ")
                }
            }
            Target::Metric { file, query } => {
                let figure = match (&query.op, &query.measure) {
                    (Op::Count, None) => format!("Count of rows in {file}"),
                    (Op::Count, Some(m)) => format!("Count of {m} values in {file}"),
                    (op, Some(m)) => format!("{} of {m} in {file}", op_word(*op)),
                    (op, None) => format!("{} in {file}", op_word(*op)),
                };
                if query.filters.is_empty() {
                    figure
                } else {
                    let conds: Vec<String> = query.filters.iter().map(filter_words).collect();
                    format!("{figure}, where {}", conds.join(" and "))
                }
            }
            Target::Join { from, to } => format!(
                "{} {} matches {} {}",
                from.file, from.column, to.file, to.column
            ),
        }
    }
}

fn op_word(op: Op) -> &'static str {
    match op {
        Op::Sum => "Sum",
        Op::Mean => "Mean",
        Op::Median => "Median",
        Op::Min => "Minimum",
        Op::Max => "Maximum",
        Op::Count => "Count",
    }
}

fn filter_words(f: &Filter) -> String {
    let op = match f.op {
        FilterOp::Is => "is",
        FilterOp::IsNot => "is not",
        FilterOp::Contains => "contains",
        FilterOp::AtLeast => "is at least",
        FilterOp::AtMost => "is at most",
        FilterOp::Above => "is above",
        FilterOp::Below => "is below",
    };
    format!("{} {op} {}", f.column, f.value)
}

/// One of the project's data files as definitions see it: its name and its columns' types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileColumns {
    pub file: String,
    pub columns: Vec<(String, ColumnType)>,
}

impl FileColumns {
    /// The columns of `table`, typed as the fact sheet types them.
    pub fn of(file: &str, table: &crate::Table) -> Self {
        let prefer_comma = table.read_notes.iter().any(|n| n.starts_with("semicolon"));
        let columns = (0..table.header.len())
            .map(|i| {
                let c = crate::profile::column(table, i, prefer_comma);
                (c.name.to_owned(), c.profile.ty)
            })
            .collect();
        Self {
            file: file.to_owned(),
            columns,
        }
    }

    fn column(&self, name: &str) -> Option<ColumnType> {
        self.columns
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(name.trim()))
            .map(|(_, t)| *t)
    }
}

/// Whether a definition fits the project's files now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Usable,
    /// Why not, in words for the person and the model: "`total` isn't a column of orders.csv
    /// any more."
    Unusable(String),
}

fn find<'a>(files: &'a [FileColumns], name: &str) -> Option<&'a FileColumns> {
    files
        .iter()
        .find(|f| f.file.eq_ignore_ascii_case(name.trim()))
}

fn has_column(files: &[FileColumns], c: &ColumnRef) -> Result<ColumnType, String> {
    let file = find(files, &c.file)
        .ok_or_else(|| format!("{} isn't one of this project's data files.", c.file))?;
    file.column(&c.column).ok_or_else(|| {
        format!(
            "{} has no column {}. Its columns are: {}.",
            file.file,
            q(&c.column),
            listed(file.columns.iter().map(|(n, _)| n.as_str()))
        )
    })
}

fn is_number(t: ColumnType) -> bool {
    matches!(t, ColumnType::Integer | ColumnType::Number)
}

impl Body {
    /// Whether every file and column it names exists in `files`, its measure is a number
    /// column, and each condition's value fits its column's type.
    pub fn fit(&self, files: &[FileColumns]) -> Fit {
        self.fit_in(files, None)
    }

    /// [`Self::fit`], checking only what's in `only` (a join's other side is another file,
    /// which the fact sheet for this one doesn't read).
    pub fn fit_in(&self, files: &[FileColumns], only: Option<&str>) -> Fit {
        let skip = |file: &str| only.is_some_and(|o| !o.eq_ignore_ascii_case(file.trim()));
        let has_column = |files: &[FileColumns], c: &ColumnRef| -> Result<(), String> {
            if skip(&c.file) {
                Ok(())
            } else {
                has_column(files, c).map(|_| ())
            }
        };
        let check = || -> Result<(), String> {
            match &self.target {
                Target::Term { column: None } => Ok(()),
                Target::Term { column: Some(c) } => has_column(files, c),
                Target::Join { from, to } => {
                    has_column(files, from)?;
                    has_column(files, to)
                }
                Target::Metric { file, query } => {
                    if skip(file) {
                        return Ok(());
                    }
                    if find(files, file).is_none() {
                        return Err(format!("{file} isn't one of this project's data files."));
                    }
                    let col = |name: &str| {
                        self::has_column(
                            files,
                            &ColumnRef {
                                file: file.clone(),
                                column: name.to_owned(),
                            },
                        )
                    };
                    if let Some(m) = &query.measure {
                        let t = col(m)?;
                        if query.op != Op::Count && !is_number(t) {
                            return Err(format!(
                                "{} needs a number column; {} isn't one.",
                                op_word(query.op),
                                q(m)
                            ));
                        }
                    }
                    for f in &query.filters {
                        let t = col(&f.column)?;
                        let ok = match t {
                            ColumnType::Date => {
                                crate::aggregate::period(&f.value).is_some()
                                    && f.op != FilterOp::Contains
                            }
                            ColumnType::Integer | ColumnType::Number => {
                                crate::aggregate::number(&f.value).is_some()
                                    && f.op != FilterOp::Contains
                            }
                            _ => !matches!(
                                f.op,
                                FilterOp::AtLeast
                                    | FilterOp::AtMost
                                    | FilterOp::Above
                                    | FilterOp::Below
                            ),
                        };
                        if !ok {
                            return Err(match t {
                                ColumnType::Date => format!(
                                    "{} is a date column: use a date like 2026-10-05, 2026-10 or \
                                     2026, and not \"contains\".",
                                    q(&f.column)
                                ),
                                ColumnType::Integer | ColumnType::Number => format!(
                                    "{} is a number column: use a number, and not \"contains\".",
                                    q(&f.column)
                                ),
                                _ => format!(
                                    "{} is a text column: use is, is not or contains.",
                                    q(&f.column)
                                ),
                            });
                        }
                    }
                    Ok(())
                }
            }
        };
        match check() {
            Ok(()) => Fit::Usable,
            Err(why) => Fit::Unusable(why),
        }
    }
}

impl Definition {
    /// The query for a call that names this metric: its operation, measure and filters
    /// exactly, plus the call's own filters (they narrow it) and grouping. A call can't
    /// change the operation or the measure.
    pub fn metric_query(
        &self,
        op: Option<Op>,
        measure: Option<&str>,
        extra: &[Filter],
        group_by: Option<String>,
    ) -> Result<Query, String> {
        let Target::Metric { query, .. } = &self.body.target else {
            return Err(format!("{} isn't a metric.", q(&self.body.name)));
        };
        if op.is_some_and(|o| o != query.op) {
            return Err(format!(
                "{} is defined as {}: leave out `op`, or ask without `metric`.",
                q(&self.body.name),
                self.body.words()
            ));
        }
        if let Some(m) = measure
            && query
                .measure
                .as_deref()
                .is_none_or(|d| !d.eq_ignore_ascii_case(m.trim()))
        {
            return Err(format!(
                "{} is defined as {}: leave out `measure`, or ask without `metric`.",
                q(&self.body.name),
                self.body.words()
            ));
        }
        let mut filters = query.filters.clone();
        filters.extend(extra.iter().cloned());
        if filters.len() > MAX_FILTERS * 2 {
            return Err("Too many conditions.".into());
        }
        Ok(Query {
            op: query.op,
            measure: query.measure.clone(),
            filters,
            group_by,
        })
    }

    /// Whether this definition concerns `file`.
    pub fn about(&self, file: &str) -> bool {
        match &self.body.target {
            Target::Term { column: None } => true,
            t => t
                .files()
                .iter()
                .any(|f| f.eq_ignore_ascii_case(file.trim())),
        }
    }
}

/// The definitions section of a fact sheet for `file`: each definition about it, numbered
/// `D1`, `D2`, …, with its status, its words and whether it's usable. Plain text, like the
/// fact sheet; the rules for using it are in the tool's description.
pub fn section(defs: &[Definition], file: &str, files: &[FileColumns]) -> Option<String> {
    let mut about: Vec<&Definition> = defs.iter().filter(|d| d.about(file)).collect();
    if about.is_empty() {
        return None;
    }
    about.sort_by_key(|d| d.body.name.to_lowercase());
    let mut s = String::from("Definitions (this project's)\n");
    for (i, d) in about.iter().enumerate() {
        let kind = match d.body.target.kind() {
            Kind::Term => "term",
            Kind::Metric => "metric",
            Kind::Join => "join",
        };
        let status = match d.body.status {
            Status::Draft => "draft",
            Status::Confirmed => "confirmed",
        };
        s.push_str(&format!(
            "D{} {} ({kind}, {status}): ",
            i + 1,
            q(&d.body.name)
        ));
        match d.body.fit_in(files, Some(file)) {
            Fit::Unusable(why) => s.push_str(&format!("not usable: {why}")),
            Fit::Usable => {
                s.push_str(&d.body.words());
                if let Some(m) = &d.body.description
                    && !matches!(d.body.target, Target::Term { column: None })
                {
                    s.push_str(&format!(". Meaning: {m}"));
                }
            }
        }
        s.push('\n');
    }
    Some(s)
}

#[cfg(test)]
mod tests;

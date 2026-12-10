//! The data tools (#366), shared by the app and `dn eval` so they behave the same:
//!
//! - `data_profile` (capability `data.profile`): the fact sheet of every sheet of a file (or
//!   the one asked for), fact ids unique across sheets (`F1`, `F2`, …);
//! - `data_aggregate` (capability `data.aggregate`): one computed answer the sheet doesn't
//!   have (a filtered sum, a mean per group), as facts `A1`, `A2`, ….
//!
//! The host finds the file and reads its bytes; this returns **plain text**. The rule for
//! the model (quote with the ids, never calculate) is in the tools' descriptions, which are
//! trusted, not in the output, which is data. Wrapping the output as untrusted content is
//! the host's job: dn-runtime does it for every tool result (ADR-0020 §2.4); until a host
//! runs on it, the host calls [`wrap`].

use crate::aggregate::{Filter, Op, Query, aggregate};
use crate::definitions::{Definition, FileColumns, Fit, Status, Target};
use crate::{FactSheet, Limits, Options, Table, kind_of, profile, read};
use dn_core::chat::ToolSpec;
use dn_core::untrusted::{NOTICE, SourceRef, block};
use serde::Deserialize;

pub const TOOL_NAME: &str = "data_profile";
pub const CAPABILITY_ID: &str = "data.profile";
pub const AGGREGATE_TOOL_NAME: &str = "data_aggregate";
pub const AGGREGATE_CAPABILITY_ID: &str = "data.aggregate";

/// Most facts across all sheets of one call, so the result stays a reasonable size.
pub const MAX_FACTS: usize = 800;

/// How the model must use a project's definitions; part of both tools' descriptions.
const DEFINITIONS_RULE: &str = "The fact sheet also lists the project's definitions (D1, D2, …): \
                                use a confirmed one as written, say \"draft\" when you use a \
                                draft, and never use one marked not usable. For a metric, ask \
                                data_aggregate with its name as `metric`.";

/// How the model must use the results; part of both tools' descriptions.
const QUOTE_RULE: &str = "Quote numbers only from the result, each followed by its id in \
                          brackets, e.g. [F12] or [A3]. Never calculate anything yourself, \
                          not even a sum, a difference or a percentage: if the result doesn't \
                          have a number, say so, or ask data_aggregate for it. Say when only \
                          part of a file was read.";

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_NAME.into(),
        description: format!(
            "Compute a fact sheet for a CSV or spreadsheet file of this project: rows, \
             missing values, sums, means, quartiles, per-group totals and totals per month, \
             each with an id like [F12]. Use it before saying anything about the numbers in \
             a data file. {DEFINITIONS_RULE} {QUOTE_RULE}"
        ),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "file": {"type": "string", "description": "The file's name, as listed in the project."},
                "sheet": {"type": "string", "description": "Only this sheet of a spreadsheet (default: every sheet)."}
            },
            "required": ["file"],
            "additionalProperties": false
        }),
    }
}

pub fn aggregate_spec() -> ToolSpec {
    ToolSpec {
        name: AGGREGATE_TOOL_NAME.into(),
        description: format!(
            "Compute one figure from a CSV or spreadsheet file of this project that its fact \
             sheet doesn't have: a sum, mean, median, minimum, maximum or count, over the \
             rows that pass every filter, optionally one per value of a column (or per \
             month of a date column). Each result has an id like [A3] and says how many \
             rows it covers. Call data_profile first to see the columns. To compute one of \
             the project's metrics, give its name as `metric` instead of `op` and `measure`: \
             it runs exactly as defined, and your `filters` and `group_by` only narrow or \
             split it. {QUOTE_RULE}"
        ),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "file": {"type": "string", "description": "The file's name, as listed in the project."},
                "sheet": {"type": "string", "description": "The sheet, for a spreadsheet with more than one."},
                "metric": {"type": "string", "description": "A metric defined for this project, by name (instead of `op` and `measure`)."},
                "op": {"type": "string", "enum": ["sum", "mean", "median", "min", "max", "count"]},
                "measure": {"type": "string", "description": "The number column (not needed to count rows)."},
                "filters": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "column": {"type": "string"},
                            "op": {"type": "string", "enum": ["is", "is_not", "contains", "at_least", "at_most", "above", "below"]},
                            "value": {"type": "string", "description": "Text, a number, or a date as 2026-10-05, a month as 2026-10, a year as 2026."}
                        },
                        "required": ["column", "op", "value"],
                        "additionalProperties": false
                    }
                },
                "group_by": {"type": "string", "description": "A text, yes/no or date column: one result per value (per month for dates)."}
            },
            "required": ["file"],
            "additionalProperties": false
        }),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    pub file: String,
    #[serde(default)]
    pub sheet: Option<String>,
}

impl Args {
    pub fn parse(arguments: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value(arguments.clone()).map_err(|e| {
            format!("The arguments don't fit the tool: {e}. Give `file` (and optionally `sheet`).")
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AggregateArgs {
    pub file: String,
    #[serde(default)]
    pub sheet: Option<String>,
    /// A metric defined for the project, by name or synonym.
    #[serde(default)]
    pub metric: Option<String>,
    #[serde(default)]
    pub op: Option<Op>,
    #[serde(default)]
    pub measure: Option<String>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub group_by: Option<String>,
}

impl AggregateArgs {
    pub fn parse(arguments: &serde_json::Value) -> Result<Self, String> {
        let args: Self = serde_json::from_value(arguments.clone()).map_err(|e| {
            format!(
                "The arguments don't fit the tool: {e}. Give `file` and `op`, and `measure`, \
                 `filters` or `group_by` as needed."
            )
        })?;
        if args.op.is_none() && args.metric.is_none() {
            return Err(
                "Give `file` and `op` (and `measure` unless counting rows), or a project \
                 metric's name as `metric`."
                    .into(),
            );
        }
        Ok(args)
    }
}

/// What a tool returns: the model's text (plain), and the sheets (for tracing an answer's
/// numbers).
#[derive(Debug)]
pub struct Profiled {
    pub text: String,
    pub sheets: Vec<FactSheet>,
}

/// Whether the tools can read a file with this name.
pub fn reads(name: &str) -> bool {
    kind_of(name).is_some()
}

/// The tables of `bytes`, or only the sheet asked for.
fn tables(name: &str, bytes: &[u8], sheet: Option<&str>) -> Result<Vec<Table>, String> {
    let tables = read(name, bytes, &Limits::default()).map_err(|e| format!("{name}: {e}."))?;
    match sheet {
        None => Ok(tables),
        Some(want) => {
            let names: Vec<String> = tables.iter().filter_map(|t| t.sheet.clone()).collect();
            let found: Vec<Table> = tables
                .into_iter()
                .filter(|t| {
                    t.sheet
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(want))
                })
                .collect();
            if found.is_empty() {
                Err(if names.is_empty() {
                    format!("{name} has no sheets: leave out `sheet`.")
                } else {
                    format!(
                        "{name} has no sheet called \"{want}\". Its sheets: {}.",
                        crate::profile::listed(names.iter().map(String::as_str))
                    )
                })
            } else {
                Ok(found)
            }
        }
    }
}

/// `data_profile` on `bytes` (the file called `name`). Errors are messages for the model.
pub fn run(name: &str, bytes: &[u8], sheet: Option<&str>) -> Result<Profiled, String> {
    run_with(name, bytes, sheet, &[])
}

/// [`run`], listing the project's definitions about this file after the fact sheet.
pub fn run_with(
    name: &str,
    bytes: &[u8],
    sheet: Option<&str>,
    definitions: &[Definition],
) -> Result<Profiled, String> {
    let tables = tables(name, bytes, sheet)?;
    let per_sheet = (MAX_FACTS / tables.len().max(1)).max(100);
    let opts = Options {
        max_facts: per_sheet,
        ..Options::default()
    };
    let mut sheets: Vec<FactSheet> = tables.iter().map(|t| profile(t, name, &opts)).collect();
    // Fact ids unique across the call: sheet 2 continues where sheet 1 stopped.
    let mut next = 1;
    for s in &mut sheets {
        for f in &mut s.facts {
            f.id = format!("F{next}");
            next += 1;
        }
    }
    let mut text = sheets
        .iter()
        .map(FactSheet::render)
        .collect::<Vec<_>>()
        .join("\n");
    // One list for the file; a definition's columns are checked against the first sheet
    // (or the one asked for), as data_aggregate reads it.
    if let Some(first) = tables.first() {
        let cols = FileColumns::of(name, first);
        if let Some(sec) =
            crate::definitions::section(definitions, name, std::slice::from_ref(&cols))
        {
            text.push('\n');
            text.push_str(&sec);
        }
    }
    Ok(Profiled { text, sheets })
}

/// `data_aggregate` on `bytes` (the file called `name`). Errors are messages for the model.
pub fn run_aggregate(name: &str, bytes: &[u8], args: &AggregateArgs) -> Result<Profiled, String> {
    run_aggregate_with(name, bytes, args, &[])
}

/// The metric `args` names, among the project's definitions about `file`, by name or
/// synonym.
fn metric<'a>(defs: &'a [Definition], file: &str, want: &str) -> Result<&'a Definition, String> {
    let metrics: Vec<&Definition> = defs
        .iter()
        .filter(|d| matches!(d.body.target, Target::Metric { .. }) && d.about(file))
        .collect();
    let want = want.trim();
    metrics
        .iter()
        .find(|d| {
            d.body.name.eq_ignore_ascii_case(want)
                || d.body.synonyms.iter().any(|s| s.eq_ignore_ascii_case(want))
        })
        .copied()
        .ok_or_else(|| {
            if metrics.is_empty() {
                format!(
                    "{file} has no metrics defined in this project: ask with `op` and `measure`."
                )
            } else {
                format!(
                    "{file} has no metric called \"{want}\". Its metrics: {}.",
                    crate::profile::listed(metrics.iter().map(|d| d.body.name.as_str()))
                )
            }
        })
}

/// [`run_aggregate`] with the project's definitions, for `metric`.
pub fn run_aggregate_with(
    name: &str,
    bytes: &[u8],
    args: &AggregateArgs,
    definitions: &[Definition],
) -> Result<Profiled, String> {
    let mut tables = tables(name, bytes, args.sheet.as_deref())?;
    if tables.len() > 1 {
        let names: Vec<String> = tables.iter().filter_map(|t| t.sheet.clone()).collect();
        return Err(format!(
            "{name} has more than one sheet ({}): say which with `sheet`.",
            crate::profile::listed(names.iter().map(String::as_str))
        ));
    }
    let table = tables.remove(0);
    let (query, used) = match &args.metric {
        None => (
            Query {
                op: args
                    .op
                    .ok_or("Give `op`, or a project metric's name as `metric`.")?,
                measure: args.measure.clone(),
                filters: args.filters.clone(),
                group_by: args.group_by.clone(),
            },
            None,
        ),
        Some(want) => {
            let def = metric(definitions, name, want)?;
            if let Fit::Unusable(why) = def
                .body
                .fit_in(&[FileColumns::of(name, &table)], Some(name))
            {
                return Err(format!(
                    "The metric \"{}\" can't be used: {why}",
                    def.body.name
                ));
            }
            let q = def.metric_query(
                args.op,
                args.measure.as_deref(),
                &args.filters,
                args.group_by.clone(),
            )?;
            (q, Some(def))
        }
    };
    let sheet = aggregate(&table, name, &query)?;
    let mut text = format!("Result for {}", sheet.source);
    if let Some(s) = &sheet.sheet {
        text.push_str(&format!(", sheet {s}"));
    }
    text.push_str(":\n");
    if let Some(def) = used {
        let status = match def.body.status {
            Status::Confirmed => "confirmed definition",
            Status::Draft => "draft definition",
        };
        text.push_str(&format!(
            "Metric \"{}\" ({status}): {}\n",
            def.body.name,
            def.body.words()
        ));
    }
    for f in &sheet.facts {
        text.push_str(&format!("[{}] {}: {}\n", f.id, f.label, f.value.text()));
    }
    for n in &sheet.notes {
        text.push_str(&format!("Note: {n}\n"));
    }
    Ok(Profiled {
        text,
        sheets: vec![sheet],
    })
}

/// The result as untrusted content, for a host whose tool results aren't wrapped for it
/// (dn-runtime wraps every tool result itself; this is for hosts until they run on it).
pub fn wrap(capability: &str, file: &str, text: &str) -> String {
    let src = SourceRef::new(format!("tool:{capability}")).attr("file", file);
    format!("{NOTICE}\n{}", block(&src, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_is_plain_text_and_the_rule_is_in_the_description() {
        let csv = b"region,revenue\nNorth,10.5\nSouth,4\n";
        let p = run("sales.csv", csv, None).unwrap();
        assert!(p.text.starts_with("Fact sheet for \"sales.csv\""));
        assert!(!p.text.contains("<<<SOURCE"), "the host wraps it");
        assert!(
            !p.text.contains("Never calculate"),
            "instructions don't go in data"
        );
        assert!(p.text.contains("[F1] rows scanned: 2"));
        assert!(spec().description.contains("Never calculate"));
        assert!(aggregate_spec().description.contains("Never calculate"));
        let w = wrap(CAPABILITY_ID, "sales.csv", &p.text);
        assert!(w.starts_with(NOTICE));
        assert!(w.contains("<<<SOURCE tool:data.profile file=\"sales.csv\"\n"));
        assert!(w.trim_end().ends_with("SOURCE>>>"));
    }

    #[test]
    fn sheets_are_chosen_by_name_and_ids_are_unique_across_them() {
        let xlsx = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/orders.xlsx"
        ))
        .unwrap();
        let p = run("orders.xlsx", &xlsx, Some("orders")).unwrap();
        assert!(p.text.contains("sheet \"Orders\""));
        assert!(
            run("orders.xlsx", &xlsx, Some("Nope"))
                .unwrap_err()
                .contains("Its sheets: \"Orders\"")
        );
        let a = AggregateArgs::parse(
            &serde_json::json!({"file": "orders.xlsx", "op": "sum", "measure": "Amount"}),
        )
        .unwrap();
        let r = run_aggregate("orders.xlsx", &xlsx, &a).unwrap();
        assert!(
            r.text.contains("[A2] sum of \"Amount\": 60.75"),
            "{}",
            r.text
        );
    }

    fn defs() -> Vec<Definition> {
        use crate::aggregate::FilterOp;
        use crate::definitions::{Body, MetricQuery, SetBy, Source};
        let metric = |name: &str, status, measure: &str| Definition {
            id: dn_core::Id::new(),
            body: Body {
                name: name.into(),
                synonyms: vec!["sales".into()],
                description: None,
                target: Target::Metric {
                    file: "orders.csv".into(),
                    query: MetricQuery {
                        op: Op::Sum,
                        measure: Some(measure.into()),
                        filters: vec![Filter {
                            column: "status".into(),
                            op: FilterOp::IsNot,
                            value: "refund".into(),
                        }],
                    },
                },
                status,
                set_by: SetBy::Person,
                set_at_ms: 0,
                source: Source::Added,
            },
            versions: vec![],
        };
        vec![
            metric("Revenue", Status::Confirmed, "amount"),
            metric("Gross", Status::Draft, "amount"),
            metric("Broken", Status::Confirmed, "total"),
        ]
    }

    const ORDERS: &[u8] = b"order_id,amount,status,ordered_on\n1,10.50,paid,2026-10-02\n2,4.00,refund,2026-10-03\n3,20.00,paid,2026-11-01\n";

    #[test]
    fn a_metric_runs_exactly_as_defined() {
        let defs = defs();
        let args = |v: serde_json::Value| AggregateArgs::parse(&v).unwrap();
        let r = run_aggregate_with(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "revenue"})),
            &defs,
        )
        .unwrap();
        assert!(r.text.contains("Metric \"Revenue\" (confirmed definition): Sum of amount in orders.csv, where status is not refund"), "{}", r.text);
        assert!(
            r.text.contains(": 30.50"),
            "the refund is left out: {}",
            r.text
        );
        // By synonym, narrowed by the call's own filter.
        let r = run_aggregate_with("orders.csv", ORDERS, &args(serde_json::json!({"file": "orders.csv", "metric": "Revenue", "filters": [{"column": "ordered_on", "op": "is", "value": "2026-10"}]})), &defs).unwrap();
        assert!(r.text.contains(": 10.50"), "{}", r.text);
        let r = run_aggregate_with(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "Gross"})),
            &defs,
        )
        .unwrap();
        assert!(r.text.contains("(draft definition)"), "{}", r.text);
        // Can't be changed, unknown, or unusable.
        let e = run_aggregate_with(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "Revenue", "op": "mean"})),
            &defs,
        )
        .unwrap_err();
        assert!(e.contains("leave out `op`"), "{e}");
        let e = run_aggregate_with(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "Profit"})),
            &defs,
        )
        .unwrap_err();
        assert!(
            e.contains("no metric called \"Profit\"") && e.contains("\"Revenue\""),
            "{e}"
        );
        let e = run_aggregate_with(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "Broken"})),
            &defs,
        )
        .unwrap_err();
        assert!(e.contains("can't be used") && e.contains("total"), "{e}");
        let e = run_aggregate(
            "orders.csv",
            ORDERS,
            &args(serde_json::json!({"file": "orders.csv", "metric": "Revenue"})),
        )
        .unwrap_err();
        assert!(e.contains("no metrics defined"), "{e}");
    }

    #[test]
    fn the_fact_sheet_lists_the_files_definitions() {
        let p = run_with("orders.csv", ORDERS, None, &defs()).unwrap();
        assert!(
            p.text.contains("Definitions (this project's)"),
            "{}",
            p.text
        );
        assert!(
            p.text
                .contains("\"Broken\" (metric, confirmed): not usable:"),
            "{}",
            p.text
        );
        assert!(
            p.text.contains("\"Gross\" (metric, draft): Sum of amount"),
            "{}",
            p.text
        );
        assert!(
            !run("orders.csv", ORDERS, None)
                .unwrap()
                .text
                .contains("Definitions")
        );
        assert!(spec().description.contains("say \"draft\""));
        assert!(aggregate_spec().description.contains("`metric`"));
    }

    #[test]
    fn bad_arguments_and_files_say_what_to_do() {
        assert!(Args::parse(&serde_json::json!({"file": "a.csv"})).is_ok());
        assert!(
            Args::parse(&serde_json::json!({"path": "a.csv"}))
                .unwrap_err()
                .contains("Give `file`")
        );
        assert!(
            AggregateArgs::parse(&serde_json::json!({"file": "a.csv", "op": "total"}))
                .unwrap_err()
                .contains("Give `file` and `op`")
        );
        assert!(
            AggregateArgs::parse(&serde_json::json!({"file": "a.csv"}))
                .unwrap_err()
                .contains("as `metric`")
        );
        assert!(
            run("notes.pdf", b"%PDF", None)
                .unwrap_err()
                .contains("isn't a file type")
        );
        assert!(
            run("empty.csv", b"\n", None)
                .unwrap_err()
                .contains("no data")
        );
        assert!(reads("A.XLSX") && reads("b.csv") && !reads("c.pdf"));
    }
}

//! The Sheets model (ADR-0024 Amendment A, A.2 and A.4a): a closed JSON schema,
//! `almend.sheet/1`, the rows form a model writes, and the validator the host runs on every
//! Sheets version before it is stored, whoever wrote it.
//!
//! A workbook is a title and up to 50 tabs. A tab's cells are keyed by reference (`"B4"`) and
//! typed: text, a number, a true or false value, a date or a formula. Because the type is a field,
//! text that starts with `=` stays text. A model writes rows instead (a row is a list, column A
//! first), which [`from_rows`] turns into cells.
//!
//! Formulas are parsed with IronCalc's parser, never run: every function must be on
//! [`FUNCTIONS`], every reference must name a tab of this workbook and fit the caps, and no formula
//! may depend on itself. Nothing is evaluated here; that needs the work budget of A.4a.
//!
//! As for Docs and Slides, findings are typed rules with paths of field names, indices and cell
//! references: **they never repeat any other document text**, because a tool result must not
//! carry text into a chat (ADR-0022 §4). What is stored is the canonical JSON written back from
//! the parsed workbook.

use crate::doc::{is_format_char, is_override_char, shape_hint, valid_lang};
use dn_core::artifact::Author;
use ironcalc_base::expressions::parser::{Node, new_parser_english};
use ironcalc_base::expressions::types::CellReferenceRC;
use ironcalc_base::language::get_default_language;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

/// The schema name and version this build writes and reads.
pub const SCHEMA: &str = "almend.sheet/1";
/// Largest workbook JSON (bytes).
pub const MAX_JSON_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_TABS: usize = 50;
/// Filled cells in all tabs together.
pub const MAX_CELLS: usize = 100_000;
/// Rows and columns a tab may use.
pub const MAX_ROWS: u32 = 20_000;
pub const MAX_COLUMNS: u32 = 100;
/// One text cell (Excel's own limit, characters).
pub const MAX_TEXT_CHARS: usize = 32_767;
pub const MAX_FORMULA_CHARS: usize = 8_192;
/// Brackets and braces inside one another in a formula (Excel's limit).
pub const MAX_FORMULA_DEPTH: usize = 64;
/// Operators in one formula. Long chains are parsed by recursion, so this bounds the parser's
/// stack; real formulas use a few dozen.
pub const MAX_FORMULA_OPERATORS: usize = 512;
/// The stack of the thread formulas are read on: four times what the caps need in a debug build.
const FORMULA_STACK_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_LANG_CHARS: usize = 35;
/// Excel's limit on a tab name (characters).
pub const MAX_TAB_NAME_CHARS: usize = 31;
pub const MAX_FORMAT_CHARS: usize = 64;
/// Column width, in characters of the default font.
pub const MAX_WIDTH: f64 = 255.0;
/// Rows and columns that may be frozen.
pub const MAX_FROZEN_ROWS: u32 = 100;
pub const MAX_FROZEN_COLUMNS: u32 = 10;
/// Cells looked at while following references to find circular ones.
pub const MAX_REFERENCE_WORK: usize = 2_000_000;
/// Findings listed in one refusal.
pub const MAX_FINDINGS: usize = 8;
/// The named number formats; any other format is an Excel format code.
pub const FORMATS: [&str; 6] = ["number", "integer", "currency", "percent", "date", "text"];

/// The functions a formula may use: every function IronCalc implements except those A.4a
/// forbids (`INDIRECT`, `OFFSET`, `CELL`, `INFO`; a link is not a formula, so `HYPERLINK` and
/// `ENCODEURL`), user-defined functions (`LAMBDA` and the functions that take one), and those
/// that make an array or a text as large as a number asks (`SEQUENCE`, `RANDARRAY`, `MUNIT`,
/// `EXPAND`, `MAKEARRAY`, `REPT`). Sorted, for `binary_search`.
pub const FUNCTIONS: [&str; 479] = [
    "ABS",
    "ACCRINT",
    "ACCRINTM",
    "ACOS",
    "ACOSH",
    "ACOT",
    "ACOTH",
    "ADDRESS",
    "AMORDEGRC",
    "AMORLINC",
    "AND",
    "ARABIC",
    "AREAS",
    "ARRAYTOTEXT",
    "ASC",
    "ASIN",
    "ASINH",
    "ATAN",
    "ATAN2",
    "ATANH",
    "AVEDEV",
    "AVERAGE",
    "AVERAGEA",
    "AVERAGEIF",
    "AVERAGEIFS",
    "BASE",
    "BESSELI",
    "BESSELJ",
    "BESSELK",
    "BESSELY",
    "BETA.DIST",
    "BETA.INV",
    "BETADIST",
    "BETAINV",
    "BIN2DEC",
    "BIN2HEX",
    "BIN2OCT",
    "BINOM.DIST",
    "BINOM.DIST.RANGE",
    "BINOM.INV",
    "BINOMDIST",
    "BITAND",
    "BITLSHIFT",
    "BITOR",
    "BITRSHIFT",
    "BITXOR",
    "CEILING",
    "CEILING.MATH",
    "CEILING.PRECISE",
    "CHAR",
    "CHIDIST",
    "CHIINV",
    "CHISQ.DIST",
    "CHISQ.DIST.RT",
    "CHISQ.INV",
    "CHISQ.INV.RT",
    "CHISQ.TEST",
    "CHITEST",
    "CHOOSE",
    "CHOOSECOLS",
    "CHOOSEROWS",
    "CLEAN",
    "CODE",
    "COLUMN",
    "COLUMNS",
    "COMBIN",
    "COMBINA",
    "COMPLEX",
    "CONCAT",
    "CONCATENATE",
    "CONFIDENCE",
    "CONFIDENCE.NORM",
    "CONFIDENCE.T",
    "CONVERT",
    "CORREL",
    "COS",
    "COSH",
    "COT",
    "COTH",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "COUPDAYBS",
    "COUPDAYS",
    "COUPDAYSNC",
    "COUPNCD",
    "COUPNUM",
    "COUPPCD",
    "COVAR",
    "COVARIANCE.P",
    "COVARIANCE.S",
    "CRITBINOM",
    "CSC",
    "CSCH",
    "CUMIPMT",
    "CUMPRINC",
    "DATE",
    "DATEDIF",
    "DATEVALUE",
    "DAVERAGE",
    "DAY",
    "DAYS",
    "DAYS360",
    "DB",
    "DCOUNT",
    "DCOUNTA",
    "DDB",
    "DEC2BIN",
    "DEC2HEX",
    "DEC2OCT",
    "DECIMAL",
    "DEGREES",
    "DELTA",
    "DEVSQ",
    "DGET",
    "DISC",
    "DMAX",
    "DMIN",
    "DOLLAR",
    "DOLLARDE",
    "DOLLARFR",
    "DPRODUCT",
    "DROP",
    "DSTDEV",
    "DSTDEVP",
    "DSUM",
    "DURATION",
    "DVAR",
    "DVARP",
    "ECMA.CEILING",
    "EDATE",
    "EFFECT",
    "EOMONTH",
    "ERF",
    "ERF.PRECISE",
    "ERFC",
    "ERFC.PRECISE",
    "ERROR.TYPE",
    "EVEN",
    "EXACT",
    "EXP",
    "EXPON.DIST",
    "EXPONDIST",
    "F.DIST",
    "F.DIST.RT",
    "F.INV",
    "F.INV.RT",
    "F.TEST",
    "FACT",
    "FACTDOUBLE",
    "FALSE",
    "FDIST",
    "FILTER",
    "FIND",
    "FINDB",
    "FINV",
    "FISHER",
    "FISHERINV",
    "FIXED",
    "FLOOR",
    "FLOOR.MATH",
    "FLOOR.PRECISE",
    "FORECAST",
    "FORECAST.ETS",
    "FORECAST.ETS.CONFINT",
    "FORECAST.ETS.SEASONALITY",
    "FORECAST.ETS.STAT",
    "FORECAST.LINEAR",
    "FORMULATEXT",
    "FREQUENCY",
    "FTEST",
    "FV",
    "FVSCHEDULE",
    "GAMMA",
    "GAMMA.DIST",
    "GAMMA.INV",
    "GAMMADIST",
    "GAMMAINV",
    "GAMMALN",
    "GAMMALN.PRECISE",
    "GAUSS",
    "GCD",
    "GEOMEAN",
    "GESTEP",
    "GROWTH",
    "HARMEAN",
    "HEX2BIN",
    "HEX2DEC",
    "HEX2OCT",
    "HLOOKUP",
    "HOUR",
    "HSTACK",
    "HYPGEOM.DIST",
    "HYPGEOMDIST",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "IMABS",
    "IMAGINARY",
    "IMARGUMENT",
    "IMCONJUGATE",
    "IMCOS",
    "IMCOSH",
    "IMCOT",
    "IMCSC",
    "IMCSCH",
    "IMDIV",
    "IMEXP",
    "IMLN",
    "IMLOG10",
    "IMLOG2",
    "IMPOWER",
    "IMPRODUCT",
    "IMREAL",
    "IMSEC",
    "IMSECH",
    "IMSIN",
    "IMSINH",
    "IMSQRT",
    "IMSUB",
    "IMSUM",
    "IMTAN",
    "INDEX",
    "INT",
    "INTERCEPT",
    "INTRATE",
    "IPMT",
    "IRR",
    "ISBLANK",
    "ISERR",
    "ISERROR",
    "ISEVEN",
    "ISFORMULA",
    "ISLOGICAL",
    "ISNA",
    "ISNONTEXT",
    "ISNUMBER",
    "ISO.CEILING",
    "ISODD",
    "ISOMITTED",
    "ISOWEEKNUM",
    "ISPMT",
    "ISREF",
    "ISTEXT",
    "KURT",
    "LARGE",
    "LCM",
    "LEFT",
    "LEFTB",
    "LEN",
    "LENB",
    "LET",
    "LINEST",
    "LN",
    "LOG",
    "LOG10",
    "LOGEST",
    "LOGINV",
    "LOGNORM.DIST",
    "LOGNORM.INV",
    "LOGNORMDIST",
    "LOOKUP",
    "LOWER",
    "MATCH",
    "MAX",
    "MAXA",
    "MAXIFS",
    "MDETERM",
    "MDURATION",
    "MEDIAN",
    "MID",
    "MIDB",
    "MIN",
    "MINA",
    "MINIFS",
    "MINUTE",
    "MINVERSE",
    "MIRR",
    "MMULT",
    "MOD",
    "MODE",
    "MODE.MULT",
    "MODE.SNGL",
    "MONTH",
    "MROUND",
    "MULTINOMIAL",
    "N",
    "NA",
    "NEGBINOM.DIST",
    "NEGBINOMDIST",
    "NETWORKDAYS",
    "NETWORKDAYS.INTL",
    "NOMINAL",
    "NORM.DIST",
    "NORM.INV",
    "NORM.S.DIST",
    "NORM.S.INV",
    "NORMDIST",
    "NORMINV",
    "NORMSDIST",
    "NORMSINV",
    "NOT",
    "NOW",
    "NPER",
    "NPV",
    "NUMBERVALUE",
    "OCT2BIN",
    "OCT2DEC",
    "OCT2HEX",
    "ODD",
    "ODDFPRICE",
    "ODDFYIELD",
    "ODDLPRICE",
    "ODDLYIELD",
    "OR",
    "PDURATION",
    "PEARSON",
    "PERCENTILE",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "PERCENTOF",
    "PERCENTRANK",
    "PERCENTRANK.EXC",
    "PERCENTRANK.INC",
    "PERMUT",
    "PERMUTATIONA",
    "PHI",
    "PI",
    "PMT",
    "POISSON",
    "POISSON.DIST",
    "POWER",
    "PPMT",
    "PRICE",
    "PRICEDISC",
    "PRICEMAT",
    "PROB",
    "PRODUCT",
    "PROPER",
    "PV",
    "QUARTILE",
    "QUARTILE.EXC",
    "QUARTILE.INC",
    "QUOTIENT",
    "RADIANS",
    "RAND",
    "RANDBETWEEN",
    "RANK",
    "RANK.AVG",
    "RANK.EQ",
    "RATE",
    "RECEIVED",
    "REGEXEXTRACT",
    "REGEXREPLACE",
    "REGEXTEST",
    "REPLACE",
    "REPLACEB",
    "RIGHT",
    "RIGHTB",
    "ROMAN",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "ROW",
    "ROWS",
    "RRI",
    "RSQ",
    "SEARCH",
    "SEARCHB",
    "SEC",
    "SECH",
    "SECOND",
    "SERIESSUM",
    "SHEET",
    "SHEETS",
    "SIGN",
    "SIN",
    "SINH",
    "SKEW",
    "SKEW.P",
    "SLN",
    "SLOPE",
    "SMALL",
    "SORT",
    "SORTBY",
    "SQRT",
    "SQRTPI",
    "STANDARDIZE",
    "STDEV",
    "STDEV.P",
    "STDEV.S",
    "STDEVA",
    "STDEVP",
    "STDEVPA",
    "STEYX",
    "SUBSTITUTE",
    "SUBTOTAL",
    "SUM",
    "SUMIF",
    "SUMIFS",
    "SUMPRODUCT",
    "SUMSQ",
    "SUMX2MY2",
    "SUMX2PY2",
    "SUMXMY2",
    "SWITCH",
    "SYD",
    "T",
    "T.DIST",
    "T.DIST.2T",
    "T.DIST.RT",
    "T.INV",
    "T.INV.2T",
    "T.TEST",
    "TAKE",
    "TAN",
    "TANH",
    "TBILLEQ",
    "TBILLPRICE",
    "TBILLYIELD",
    "TDIST",
    "TEXT",
    "TEXTAFTER",
    "TEXTBEFORE",
    "TEXTJOIN",
    "TEXTSPLIT",
    "TIME",
    "TIMEVALUE",
    "TINV",
    "TOCOL",
    "TODAY",
    "TOROW",
    "TRANSPOSE",
    "TREND",
    "TRIM",
    "TRIMMEAN",
    "TRIMRANGE",
    "TRUE",
    "TRUNC",
    "TTEST",
    "TYPE",
    "UNICHAR",
    "UNICODE",
    "UNIQUE",
    "UPPER",
    "VALUE",
    "VALUETOTEXT",
    "VAR",
    "VAR.P",
    "VAR.S",
    "VARA",
    "VARP",
    "VARPA",
    "VDB",
    "VLOOKUP",
    "VSTACK",
    "WEEKDAY",
    "WEEKNUM",
    "WEIBULL",
    "WEIBULL.DIST",
    "WORKDAY",
    "WORKDAY.INTL",
    "WRAPCOLS",
    "WRAPROWS",
    "XIRR",
    "XLOOKUP",
    "XMATCH",
    "XNPV",
    "XOR",
    "YEAR",
    "YEARFRAC",
    "YIELD",
    "YIELDDISC",
    "YIELDMAT",
    "Z.TEST",
    "ZTEST",
];

/// A workbook as it is stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workbook {
    pub schema: String,
    pub lang: String,
    pub title: String,
    /// The ISO 4217 code the `currency` format shows (`"EUR"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    pub sheets: Vec<Tab>,
}

/// One tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub name: String,
    /// Width and format by column, column A first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Column>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<Freeze>,
    /// A style by row number (1 is the first row).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub styles: BTreeMap<u32, RowStyle>,
    pub cells: BTreeMap<String, Cell>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Freeze {
    #[serde(default)]
    pub rows: u32,
    #[serde(default)]
    pub columns: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowStyle {
    Title,
    Note,
    Header,
    Section,
    Total,
}

/// A typed cell. A formula is written without its leading `=`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum Cell {
    Text {
        v: String,
    },
    Number {
        v: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fmt: Option<String>,
    },
    Bool {
        v: bool,
    },
    /// An ISO 8601 date (`2026-12-31`) or date and time (`2026-12-31T09:30`).
    Date {
        v: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fmt: Option<String>,
    },
    Formula {
        f: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fmt: Option<String>,
    },
}

/// A workbook as a model writes it: rows instead of cells.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsWorkbook {
    pub lang: String,
    pub title: String,
    #[serde(default)]
    pub currency: Option<String>,
    pub sheets: Vec<RowsTab>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsTab {
    pub name: String,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub freeze: Option<Freeze>,
    #[serde(default)]
    pub styles: BTreeMap<u32, RowStyle>,
    /// A row is a list, column A first; `null` or a missing value is an empty cell.
    pub rows: Vec<Vec<Option<RowValue>>>,
}

/// One value in a row: a number, text (always text, even with a leading `=`), `true` or `false`,
/// or an object with exactly one of `f` (a formula), `date` or `v`, and an optional `format`.
#[derive(Clone, Debug)]
pub enum RowValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Object(Box<RowObject>),
}

#[derive(Clone, Debug, Default)]
pub struct RowObject {
    pub f: Option<String>,
    pub date: Option<String>,
    pub v: Option<Scalar>,
    pub format: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Scalar {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// Read by hand rather than derived: a derived struct would also take a list (`["x"]` as
/// `{"f": "x"}`), and the error never quotes the value.
impl<'de> Deserialize<'de> for RowValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        use serde_json::Value;
        let wrong =
            || D::Error::custom("a value isn't a number, text, true, false, null or a cell object");
        let scalar = |v: Value| match v {
            Value::Bool(b) => Some(Scalar::Bool(b)),
            Value::Number(n) => n.as_f64().map(Scalar::Number),
            Value::String(t) => Some(Scalar::Text(t)),
            _ => None,
        };
        let text = |v: Value| match v {
            Value::String(t) => Some(t),
            _ => None,
        };
        Ok(match Value::deserialize(d)? {
            Value::Object(map) => {
                let mut o = RowObject::default();
                for (k, v) in map {
                    match k.as_str() {
                        "f" => o.f = Some(text(v).ok_or_else(wrong)?),
                        "date" => o.date = Some(text(v).ok_or_else(wrong)?),
                        "format" => o.format = Some(text(v).ok_or_else(wrong)?),
                        "v" => o.v = Some(scalar(v).ok_or_else(wrong)?),
                        _ => return Err(wrong()),
                    }
                }
                RowValue::Object(Box::new(o))
            }
            v => match scalar(v).ok_or_else(wrong)? {
                Scalar::Bool(b) => RowValue::Bool(b),
                Scalar::Number(n) => RowValue::Number(n),
                Scalar::Text(t) => RowValue::Text(t),
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    TooLarge,
    NotJson,
    WrongShape,
    NewerSchema,
    UnknownSchema,
    BadLang,
    BadTitle,
    BadCurrency,
    NoTabs,
    TooManyTabs,
    BadTabName,
    DuplicateTabName,
    TooManyColumns,
    BadWidth,
    BadFormat,
    BadFreeze,
    BadStyleRow,
    TooManyRows,
    TooManyCells,
    BadCellKey,
    EmptyText,
    TextTooLong,
    BadText,
    BadDate,
    FormatOnText,
    CellNeedsOneValue,
    EmptyFormula,
    FormulaTooLong,
    FormulaTooDeep,
    FormulaTooComplex,
    FormulaSyntax,
    UnknownFunction,
    FunctionNotAllowed,
    UnknownName,
    BadReference,
    ReferenceOutsideCaps,
    ReachesPastData,
    Circular,
    TooManyReferences,
    FormulasUnchecked,
}

impl Rule {
    /// A stable code for the rule, for tests and logs.
    pub fn code(self) -> &'static str {
        match self {
            Rule::TooLarge => "too_large",
            Rule::NotJson => "not_json",
            Rule::WrongShape => "wrong_shape",
            Rule::NewerSchema => "newer_schema",
            Rule::UnknownSchema => "unknown_schema",
            Rule::BadLang => "bad_lang",
            Rule::BadTitle => "bad_title",
            Rule::BadCurrency => "bad_currency",
            Rule::NoTabs => "no_tabs",
            Rule::TooManyTabs => "too_many_tabs",
            Rule::BadTabName => "bad_tab_name",
            Rule::DuplicateTabName => "duplicate_tab_name",
            Rule::TooManyColumns => "too_many_columns",
            Rule::BadWidth => "bad_width",
            Rule::BadFormat => "bad_format",
            Rule::BadFreeze => "bad_freeze",
            Rule::BadStyleRow => "bad_style_row",
            Rule::TooManyRows => "too_many_rows",
            Rule::TooManyCells => "too_many_cells",
            Rule::BadCellKey => "bad_cell_key",
            Rule::EmptyText => "empty_text",
            Rule::TextTooLong => "text_too_long",
            Rule::BadText => "bad_text",
            Rule::BadDate => "bad_date",
            Rule::FormatOnText => "format_on_text",
            Rule::CellNeedsOneValue => "cell_needs_one_value",
            Rule::EmptyFormula => "empty_formula",
            Rule::FormulaTooLong => "formula_too_long",
            Rule::FormulaTooDeep => "formula_too_deep",
            Rule::FormulaTooComplex => "formula_too_complex",
            Rule::FormulaSyntax => "formula_syntax",
            Rule::UnknownFunction => "unknown_function",
            Rule::FunctionNotAllowed => "function_not_allowed",
            Rule::UnknownName => "unknown_name",
            Rule::BadReference => "bad_reference",
            Rule::ReferenceOutsideCaps => "reference_outside_caps",
            Rule::ReachesPastData => "reaches_past_data",
            Rule::Circular => "circular",
            Rule::TooManyReferences => "too_many_references",
            Rule::FormulasUnchecked => "formulas_unchecked",
        }
    }

    /// What the rule asks, in words a model can act on.
    pub fn text(self) -> &'static str {
        match self {
            Rule::TooLarge => "a workbook is at most 6 MB of JSON",
            Rule::NotJson => "the workbook isn't valid JSON",
            Rule::WrongShape => "the workbook doesn't have the expected fields",
            Rule::NewerSchema => "This was made with a newer version of Almend",
            Rule::UnknownSchema => "the schema is `almend.sheet/1`",
            Rule::BadLang => "the language is a tag such as `en` or `pt-BR`",
            Rule::BadTitle => "the title is 1 to 200 characters on one line",
            Rule::BadCurrency => "the currency is a three-letter ISO 4217 code such as `EUR`",
            Rule::NoTabs => "a workbook has at least one tab",
            Rule::TooManyTabs => "a workbook has at most 50 tabs",
            Rule::BadTabName => {
                "a tab name is 1 to 31 characters, without `: \\ / ? * [ ]`, not starting or \
                 ending with an apostrophe, and not `History`"
            }
            Rule::DuplicateTabName => "tab names differ, ignoring case",
            Rule::TooManyColumns => "a tab uses at most 100 columns (A to CV)",
            Rule::BadWidth => "a column width is 1 to 255 characters",
            Rule::BadFormat => {
                "a format is `number`, `integer`, `currency`, `percent`, `date`, `text` or an \
                 Excel format code of at most 64 characters"
            }
            Rule::BadFreeze => "at most 100 rows and 10 columns can be frozen",
            Rule::BadStyleRow => "a style names a row from 1 to 20000",
            Rule::TooManyRows => "a tab uses at most 20000 rows",
            Rule::TooManyCells => "a workbook has at most 100000 filled cells",
            Rule::BadCellKey => "a cell is keyed by a reference such as `B4`, within A1:CV20000",
            Rule::EmptyText => "a text cell isn't empty; leave the cell out instead",
            Rule::TextTooLong => "a text cell is at most 32767 characters",
            Rule::BadText => "text has no control characters other than a line break or a tab",
            Rule::BadDate => "a date is `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM[:SS]`, from 1900 to 9999",
            Rule::FormatOnText => "a format applies to a number, a date or a formula",
            Rule::CellNeedsOneValue => "a cell object has exactly one of `f`, `date` or `v`",
            Rule::EmptyFormula => "a formula isn't empty",
            Rule::FormulaTooLong => "a formula is at most 8192 characters",
            Rule::FormulaTooDeep => "a formula nests at most 64 brackets",
            Rule::FormulaTooComplex => "a formula has at most 512 operators",
            Rule::FormulaSyntax => "the formula can't be read",
            Rule::UnknownFunction => "the formula calls a function that doesn't exist",
            Rule::FunctionNotAllowed => "this function isn't supported in a sheet",
            Rule::UnknownName => {
                "the formula uses a name that isn't a cell, a tab or a function; put a tab name \
                 with spaces in quotes, as in `'Balance sheet'!B4`"
            }
            Rule::BadReference => "a reference names a tab that isn't in this workbook",
            Rule::ReferenceOutsideCaps => "a reference reaches outside A1:CV20000",
            Rule::ReachesPastData => {
                "a reference reaches past the last filled row or column of its tab"
            }
            Rule::Circular => "the formula depends on its own result",
            Rule::TooManyReferences => {
                "the formulas refer to too many cells to check; use smaller ranges"
            }
            Rule::FormulasUnchecked => {
                "the formulas couldn't be checked, so the sheet wasn't saved; simplify them"
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub rule: Rule,
    /// For a wrong shape: the parser's hint with every quoted value left out. For a formula:
    /// where it stops reading, or the function by IronCalc's own name.
    pub hint: Option<String>,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(f, "{}", self.rule.text())?;
        } else {
            write!(f, "`{}`: {}", self.path, self.rule.text())?;
        }
        match &self.hint {
            Some(h) => write!(f, ": {h}"),
            None => Ok(()),
        }
    }
}

/// A workbook the host accepts, plus the warnings that didn't stop it.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub workbook: Workbook,
    pub warnings: Vec<Finding>,
}

impl Checked {
    /// The canonical JSON that is stored.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.workbook).expect("a Workbook always serialises")
    }
}

/// A refusal: up to [`MAX_FINDINGS`] errors (more are dropped), no workbook text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub errors: Vec<Finding>,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.errors.iter().enumerate() {
            if i > 0 {
                write!(f, "; ")?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

fn refuse(path: &str, rule: Rule, hint: Option<String>) -> Refused {
    Refused {
        errors: vec![Finding {
            path: path.to_owned(),
            rule,
            hint,
        }],
    }
}

/// Parse and check a stored workbook. A reference past a tab's data is an error for a model's
/// write and a warning for a person's, so a person can always save (A.2); every other rule is an
/// error for anyone.
pub fn check(bytes: &[u8], author: Author) -> Result<Checked, Refused> {
    if bytes.len() > MAX_JSON_BYTES {
        return Err(refuse("", Rule::TooLarge, None));
    }
    // serde's error text can quote workbook text, so it is never shown as it is.
    let workbook: Workbook = match serde_json::from_slice(bytes) {
        Ok(w) => w,
        Err(e) if e.is_syntax() || e.is_eof() => return Err(refuse("", Rule::NotJson, None)),
        Err(e) => return Err(wrong_shape(bytes, &e, "cells", tab_shape)),
    };
    checked(workbook, author)
}

/// Turn a model's rows into a workbook and check it as [`check`] does.
pub fn from_rows(bytes: &[u8], author: Author) -> Result<Checked, Refused> {
    if bytes.len() > MAX_JSON_BYTES {
        return Err(refuse("", Rule::TooLarge, None));
    }
    let rows: RowsWorkbook = match serde_json::from_slice(bytes) {
        Ok(w) => w,
        Err(e) if e.is_syntax() || e.is_eof() => return Err(refuse("", Rule::NotJson, None)),
        Err(e) => return Err(wrong_shape(bytes, &e, "rows", rows_tab_shape)),
    };
    let mut errors = Vec::new();
    let mut filled = 0usize;
    let mut sheets = Vec::with_capacity(rows.sheets.len());
    for (i, t) in rows.sheets.into_iter().enumerate() {
        let mut cells = BTreeMap::new();
        if t.rows.len() > MAX_ROWS as usize {
            errors.push(finding(&format!("sheets[{i}].rows"), Rule::TooManyRows));
        }
        for (r, row) in t.rows.into_iter().enumerate().take(MAX_ROWS as usize) {
            if row.len() > MAX_COLUMNS as usize {
                errors.push(finding(
                    &format!("sheets[{i}].rows[{r}]"),
                    Rule::TooManyColumns,
                ));
                continue;
            }
            for (c, value) in row.into_iter().enumerate() {
                let Some(value) = value else { continue };
                // Counted here, so a 6 MB body of small numbers stops at the cap.
                filled += 1;
                if filled > MAX_CELLS {
                    return Err(refuse("sheets", Rule::TooManyCells, None));
                }
                let key = cell_key(r as u32 + 1, c as u32 + 1);
                match row_cell(value) {
                    Ok(cell) => {
                        cells.insert(key, cell);
                    }
                    Err(rule) => errors.push(finding(&format!("sheets[{i}].cells.{key}"), rule)),
                }
            }
        }
        sheets.push(Tab {
            name: t.name,
            columns: t.columns,
            freeze: t.freeze,
            styles: t.styles,
            cells,
        });
    }
    if !errors.is_empty() {
        errors.truncate(MAX_FINDINGS);
        return Err(Refused { errors });
    }
    checked(
        Workbook {
            schema: SCHEMA.to_owned(),
            lang: rows.lang,
            title: rows.title,
            currency: rows.currency,
            sheets,
        },
        author,
    )
}

fn finding(path: &str, rule: Rule) -> Finding {
    Finding {
        path: path.to_owned(),
        rule,
        hint: None,
    }
}

/// One row value as a cell, or the rule an object breaks.
fn row_cell(value: RowValue) -> Result<Cell, Rule> {
    Ok(match value {
        RowValue::Bool(v) => Cell::Bool { v },
        RowValue::Number(v) => Cell::Number { v, fmt: None },
        RowValue::Text(v) => Cell::Text { v },
        RowValue::Object(o) => match (o.f, o.date, o.v, o.format) {
            (Some(f), None, None, fmt) => Cell::Formula { f, fmt },
            (None, Some(v), None, fmt) => Cell::Date { v, fmt },
            (None, None, Some(Scalar::Number(v)), fmt) => Cell::Number { v, fmt },
            (None, None, Some(Scalar::Text(v)), None) => Cell::Text { v },
            (None, None, Some(Scalar::Bool(v)), None) => Cell::Bool { v },
            (None, None, Some(_), Some(_)) => return Err(Rule::FormatOnText),
            _ => return Err(Rule::CellNeedsOneValue),
        },
    })
}

fn tab_shape(v: &serde_json::Value) -> Option<serde_json::Error> {
    serde_json::from_value::<Tab>(v.clone()).err()
}

fn rows_tab_shape(v: &serde_json::Value) -> Option<serde_json::Error> {
    serde_json::from_value::<RowsTab>(v.clone()).err()
}

/// The finding for a workbook the parser refused: the first tab that doesn't parse, by its place,
/// and within it the first cell (`cells`) or row (`rows`) that doesn't, with the parser's hint.
fn wrong_shape(
    bytes: &[u8],
    whole: &serde_json::Error,
    inner: &str,
    tab_error: fn(&serde_json::Value) -> Option<serde_json::Error>,
) -> Refused {
    let mut path = String::new();
    let mut hint = shape_hint(&whole.to_string());
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(tabs) = v.get("sheets").and_then(|s| s.as_array())
        && let Some((i, e)) = tabs
            .iter()
            .enumerate()
            .find_map(|(i, t)| tab_error(t).map(|e| (i, e)))
    {
        path = format!("sheets[{i}]");
        hint = shape_hint(&e.to_string());
        if inner == "cells"
            && let Some(cells) = tabs[i].get("cells").and_then(|c| c.as_object())
            && let Some((key, e)) = cells.iter().find_map(|(k, c)| {
                serde_json::from_value::<Cell>(c.clone())
                    .err()
                    .map(|e| (k, e))
            })
        {
            // A key is shown only when it is a cell reference, never other text.
            if parse_key(key).is_some() {
                path = format!("sheets[{i}].cells.{key}");
            }
            hint = shape_hint(&e.to_string());
        }
        if inner == "rows"
            && let Some(rows) = tabs[i].get("rows").and_then(|r| r.as_array())
            && let Some(r) = rows.iter().position(|row| {
                serde_json::from_value::<Vec<Option<RowValue>>>(row.clone()).is_err()
            })
        {
            path = format!("sheets[{i}].rows[{r}]");
            hint = Some(
                "a value is a number, text, `true`, `false`, `null` or an object with `f`, \
                 `date` or `v` and an optional `format`"
                    .to_owned(),
            );
        }
    }
    refuse(&path, Rule::WrongShape, hint)
}

/// Normalise (a formula's leading `=` is dropped) and check a parsed workbook.
fn checked(mut workbook: Workbook, author: Author) -> Result<Checked, Refused> {
    for tab in &mut workbook.sheets {
        for cell in tab.cells.values_mut() {
            if let Cell::Formula { f, .. } = cell
                && let Some(rest) = f.strip_prefix('=')
            {
                *f = rest.to_owned();
            }
        }
    }
    let mut cx = Cx {
        author,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    cx.workbook(&workbook);
    if !cx.errors.is_empty() {
        return Err(Refused { errors: cx.errors });
    }
    Ok(Checked {
        workbook,
        warnings: cx.warnings,
    })
}

struct Cx {
    author: Author,
    errors: Vec<Finding>,
    warnings: Vec<Finding>,
}

/// A rectangle of cells a formula refers to, on tab `tab`, 1-based and inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    tab: usize,
    rows: (u32, u32),
    columns: (u32, u32),
}

impl Area {
    /// Every row: a whole column, such as `B:B`.
    fn all_rows(&self) -> bool {
        self.rows == (1, EXCEL_ROWS as u32)
    }

    /// Every column: a whole row, such as `2:2`.
    fn all_columns(&self) -> bool {
        self.columns == (1, EXCEL_COLUMNS as u32)
    }

    /// Within A1:CV20000, where a whole column or row counts as its tab's rows or columns; the
    /// whole grid doesn't.
    fn within_caps(&self) -> bool {
        (self.rows.1 <= MAX_ROWS || self.all_rows())
            && (self.columns.1 <= MAX_COLUMNS || self.all_columns())
            && !(self.all_rows() && self.all_columns())
    }
}

/// Excel's last row and column, which a whole-column or whole-row reference spans.
const EXCEL_ROWS: i32 = 1_048_576;
const EXCEL_COLUMNS: i32 = 16_384;

impl Cx {
    fn err(&mut self, path: &str, rule: Rule) {
        self.err_hint(path, rule, None);
    }

    fn err_hint(&mut self, path: &str, rule: Rule, hint: Option<String>) {
        if self.errors.len() < MAX_FINDINGS {
            self.errors.push(Finding {
                path: path.to_owned(),
                rule,
                hint,
            });
        }
    }

    /// A rule that stops a model but only warns a person.
    fn style(&mut self, path: &str, rule: Rule) {
        if self.author == Author::Model {
            self.err(path, rule);
        } else if self.warnings.len() < MAX_FINDINGS {
            self.warnings.push(finding(path, rule));
        }
    }

    fn workbook(&mut self, w: &Workbook) {
        if w.schema != SCHEMA {
            let newer = w
                .schema
                .strip_prefix("almend.sheet/")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n > 1);
            let rule = if newer {
                Rule::NewerSchema
            } else {
                Rule::UnknownSchema
            };
            self.err("schema", rule);
            return;
        }
        if !valid_lang(&w.lang) || w.lang.len() > MAX_LANG_CHARS {
            self.err("lang", Rule::BadLang);
        }
        if w.title.trim().is_empty()
            || w.title.chars().count() > MAX_TITLE_CHARS
            || w.title.chars().any(|c| c.is_control() || is_format_char(c))
        {
            self.err("title", Rule::BadTitle);
        }
        if let Some(c) = &w.currency
            && !(c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()))
        {
            self.err("currency", Rule::BadCurrency);
        }
        if w.sheets.is_empty() {
            self.err("sheets", Rule::NoTabs);
            return;
        }
        if w.sheets.len() > MAX_TABS {
            self.err("sheets", Rule::TooManyTabs);
            return;
        }
        let filled: usize = w.sheets.iter().map(|t| t.cells.len()).sum();
        if filled > MAX_CELLS {
            self.err("sheets", Rule::TooManyCells);
            return;
        }
        let mut names = HashSet::new();
        for (i, t) in w.sheets.iter().enumerate() {
            let p = format!("sheets[{i}]");
            if !valid_tab_name(&t.name) {
                self.err(&format!("{p}.name"), Rule::BadTabName);
            } else if !names.insert(t.name.to_lowercase()) {
                self.err(&format!("{p}.name"), Rule::DuplicateTabName);
            }
            self.tab(t, &p);
        }
        if self.errors.is_empty() {
            // IronCalc parses by recursion: at the caps a debug build needs about 2 MB of stack,
            // which the caller's thread may not have, so formulas are read on a thread of their
            // own with room to spare.
            // A panic in the parser, or a thread that can't start, is a typed refusal: the
            // workbook is not stored.
            if !on_big_stack(|| self.formulas(w)) {
                self.errors.clear();
                self.err("sheets", Rule::FormulasUnchecked);
            }
        }
    }

    fn tab(&mut self, t: &Tab, p: &str) {
        if t.columns.len() > MAX_COLUMNS as usize {
            self.err(&format!("{p}.columns"), Rule::TooManyColumns);
        }
        for (c, col) in t.columns.iter().enumerate().take(MAX_COLUMNS as usize) {
            if let Some(w) = col.width
                && !(1.0..=MAX_WIDTH).contains(&w)
            {
                self.err(&format!("{p}.columns[{c}].width"), Rule::BadWidth);
            }
            if let Some(f) = &col.format {
                self.format(f, &format!("{p}.columns[{c}].format"));
            }
        }
        if let Some(f) = t.freeze
            && (f.rows > MAX_FROZEN_ROWS || f.columns > MAX_FROZEN_COLUMNS)
        {
            self.err(&format!("{p}.freeze"), Rule::BadFreeze);
        }
        for row in t.styles.keys() {
            if !(1..=MAX_ROWS).contains(row) {
                self.err(&format!("{p}.styles"), Rule::BadStyleRow);
                break;
            }
        }
        for (key, cell) in &t.cells {
            let Some(_) = parse_key(key) else {
                self.err(&format!("{p}.cells"), Rule::BadCellKey);
                continue;
            };
            let cp = format!("{p}.cells.{key}");
            match cell {
                Cell::Text { v } => {
                    if v.is_empty() {
                        self.err(&cp, Rule::EmptyText);
                    } else if v.chars().count() > MAX_TEXT_CHARS {
                        self.err(&cp, Rule::TextTooLong);
                    } else if v
                        .chars()
                        .any(|c| (c.is_control() && c != '\n' && c != '\t') || is_override_char(c))
                    {
                        self.err(&cp, Rule::BadText);
                    }
                }
                Cell::Number { fmt, .. } => {
                    if let Some(f) = fmt {
                        self.format(f, &format!("{cp}.fmt"));
                    }
                }
                Cell::Bool { .. } => {}
                Cell::Date { v, fmt } => {
                    if !valid_date(v) {
                        self.err(&cp, Rule::BadDate);
                    }
                    if let Some(f) = fmt {
                        self.format(f, &format!("{cp}.fmt"));
                    }
                }
                Cell::Formula { f, fmt } => {
                    if let Some(fm) = fmt {
                        self.format(fm, &format!("{cp}.fmt"));
                    }
                    if f.trim().is_empty() {
                        self.err(&cp, Rule::EmptyFormula);
                    } else if f.chars().count() > MAX_FORMULA_CHARS {
                        self.err(&cp, Rule::FormulaTooLong);
                    } else if let Err(rule) = prescan(f) {
                        self.err(&cp, rule);
                    }
                }
            }
        }
    }

    fn format(&mut self, f: &str, path: &str) {
        if FORMATS.contains(&f) {
            return;
        }
        if f.trim().is_empty()
            || f.chars().count() > MAX_FORMAT_CHARS
            || f.chars().any(|c| c.is_control() || is_format_char(c))
        {
            self.err(path, Rule::BadFormat);
        }
    }

    /// Parses every formula (each already passed [`prescan`]), checks its functions, names and
    /// references, then looks for formulas that depend on themselves.
    fn formulas(&mut self, w: &Workbook) {
        let names: Vec<String> = w.sheets.iter().map(|t| t.name.clone()).collect();
        let mut parser = new_parser_english(names.clone(), vec![], HashMap::new());
        // The last filled row and column of each tab.
        let extent: Vec<(u32, u32)> = w
            .sheets
            .iter()
            .map(|t| {
                t.cells
                    .keys()
                    .filter_map(|k| parse_key(k))
                    .fold((0, 0), |(r, c), (kr, kc)| (r.max(kr), c.max(kc)))
            })
            .collect();
        // Every formula cell, and what it refers to.
        let mut nodes: Vec<(usize, u32, u32)> = Vec::new();
        let mut refs: Vec<Vec<Area>> = Vec::new();
        for (ti, t) in w.sheets.iter().enumerate() {
            for (key, cell) in &t.cells {
                let Cell::Formula { f, .. } = cell else {
                    continue;
                };
                let Some((row, col)) = parse_key(key) else {
                    continue;
                };
                let cp = format!("sheets[{ti}].cells.{key}");
                let context = CellReferenceRC {
                    sheet: t.name.clone(),
                    row: row as i32,
                    column: col as i32,
                };
                let node = parser.parse(f, &context);
                let mut walk = Walk {
                    at: &context,
                    areas: Vec::new(),
                    found: Vec::new(),
                    scope: Vec::new(),
                };
                walk.node(&node);
                let areas = walk.areas;
                for (rule, hint) in walk.found {
                    self.err_hint(&cp, rule, hint);
                }
                for a in &areas {
                    if !a.within_caps() {
                        self.err(&cp, Rule::ReferenceOutsideCaps);
                    } else if !a.all_rows() && !a.all_columns() {
                        // A whole column or row isn't held to the tab's data.
                        let (last_row, last_col) = extent[a.tab];
                        if a.rows.1 > last_row || a.columns.1 > last_col {
                            self.style(&cp, Rule::ReachesPastData);
                        }
                    }
                }
                nodes.push((ti, row, col));
                refs.push(areas);
            }
        }
        if self.errors.is_empty() {
            self.circular(&nodes, &refs);
        }
    }

    /// Finds a formula that depends on itself, through any chain of formulas. A formula that
    /// refers to a range holding itself counts, as in Excel. The work (cells looked at) is
    /// capped, so a workbook of whole-column references can't make the check slow.
    fn circular(&mut self, nodes: &[(usize, u32, u32)], refs: &[Vec<Area>]) {
        // Formula cells by tab and column, sorted by row.
        let mut by_column: HashMap<(usize, u32), Vec<(u32, usize)>> = HashMap::new();
        for (i, &(t, r, c)) in nodes.iter().enumerate() {
            by_column.entry((t, c)).or_default().push((r, i));
        }
        for v in by_column.values_mut() {
            v.sort_unstable();
        }
        let mut work = 0usize;
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (i, areas) in refs.iter().enumerate() {
            for a in areas {
                let rows = (a.rows.0, a.rows.1.min(MAX_ROWS));
                let cols = (a.columns.0, a.columns.1.min(MAX_COLUMNS));
                for c in cols.0..=cols.1 {
                    work += 1;
                    if let Some(list) = by_column.get(&(a.tab, c)) {
                        let start = list.partition_point(|&(r, _)| r < rows.0);
                        for &(r, j) in &list[start..] {
                            if r > rows.1 {
                                break;
                            }
                            work += 1;
                            edges[i].push(j);
                        }
                    }
                    if work > MAX_REFERENCE_WORK {
                        self.err("sheets", Rule::TooManyReferences);
                        return;
                    }
                }
            }
        }
        // Depth-first, with an explicit stack: 0 not seen, 1 on the path, 2 done.
        let mut state = vec![0u8; nodes.len()];
        for start in 0..nodes.len() {
            if state[start] != 0 {
                continue;
            }
            let mut stack = vec![(start, 0usize)];
            state[start] = 1;
            while let Some(&mut (n, ref mut next)) = stack.last_mut() {
                if let Some(&m) = edges[n].get(*next) {
                    *next += 1;
                    match state[m] {
                        0 => {
                            state[m] = 1;
                            stack.push((m, 0));
                        }
                        1 => {
                            let (t, r, c) = nodes[m];
                            self.err(
                                &format!("sheets[{t}].cells.{}", cell_key(r, c)),
                                Rule::Circular,
                            );
                            return;
                        }
                        _ => {}
                    }
                } else {
                    state[n] = 2;
                    stack.pop();
                }
            }
        }
    }
}

/// Column letters from which IronCalc's column arithmetic overflows an `i32` (26^7 > 2^31).
const OVERFLOWING_COLUMN_LETTERS: usize = 7;

/// Runs `f` on a thread with a [`FORMULA_STACK_BYTES`] stack; `false` if the thread couldn't
/// start or `f` panicked (the panic stays on that thread).
fn on_big_stack(f: impl FnOnce() + Send) -> bool {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("sheet-formulas".to_owned())
            .stack_size(FORMULA_STACK_BYTES)
            .spawn_scoped(s, f)
            .is_ok_and(|reader| reader.join().is_ok())
    })
}

/// Checks the size of a formula before it is parsed: brackets and braces nested at most
/// [`MAX_FORMULA_DEPTH`] deep and at most [`MAX_FORMULA_OPERATORS`] operators, outside text in
/// double quotes and tab names in single quotes. IronCalc parses by recursion, and a formula of
/// a few hundred brackets or a few thousand signs runs a thread out of stack.
fn prescan(f: &str) -> Result<(), Rule> {
    let mut depth = 0usize;
    let mut operators = 0usize;
    let mut in_text = false;
    let mut in_name = false;
    // IronCalc reads letters as a column straight after `$`, `!` or `:`, and when a `$` ends the
    // word they are in (`abcdefgh0$1`), even before a `(`, with arithmetic that overflows from
    // seven letters (a panic in a debug build). Such a run is refused here; the caps stop at two
    // letters (CV). A word is any run of letters, digits, `_` and `.`: at least what IronCalc's
    // tokens are made of.
    let mut run = 0usize;
    let mut run_after_mark = false;
    let mut long_run_in_word = false;
    let mut prev_mark = false;
    for c in f.chars() {
        if in_text || in_name {
            match c {
                '"' if in_text => in_text = false,
                '\'' if in_name => in_name = false,
                _ => {}
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            if run == 0 {
                run_after_mark = prev_mark;
            }
            run += 1;
            prev_mark = false;
            continue;
        }
        if run >= OVERFLOWING_COLUMN_LETTERS {
            if run_after_mark {
                return Err(Rule::ReferenceOutsideCaps);
            }
            long_run_in_word = true;
        }
        run = 0;
        prev_mark = matches!(c, '$' | '!' | ':');
        if c.is_alphanumeric() || c == '_' || c == '.' {
            continue;
        }
        if long_run_in_word && c == '$' {
            return Err(Rule::ReferenceOutsideCaps);
        }
        long_run_in_word = false;
        match c {
            '"' => in_text = true,
            '\'' => in_name = true,
            '(' | '{' => {
                depth += 1;
                if depth > MAX_FORMULA_DEPTH {
                    return Err(Rule::FormulaTooDeep);
                }
            }
            ')' | '}' => depth = depth.saturating_sub(1),
            '+' | '-' | '*' | '/' | '^' | '&' | '%' | '=' | '<' | '>' | ':' | '@' | '#' => {
                operators += 1;
                if operators > MAX_FORMULA_OPERATORS {
                    return Err(Rule::FormulaTooComplex);
                }
            }
            _ => {}
        }
    }
    if run >= OVERFLOWING_COLUMN_LETTERS && run_after_mark {
        return Err(Rule::ReferenceOutsideCaps);
    }
    Ok(())
}

/// What one formula refers to and what it may not do, found by [`Walk::node`].
struct Walk<'a> {
    at: &'a CellReferenceRC,
    areas: Vec<Area>,
    found: Vec<(Rule, Option<String>)>,
    /// The names `LET` has bound around the node being walked, upper-cased.
    scope: Vec<String>,
}

impl Walk<'_> {
    fn node(&mut self, node: &Node) {
        let at = self.at;
        let row = |abs: bool, r: i32| if abs { r } else { at.row + r };
        let col = |abs: bool, c: i32| if abs { c } else { at.column + c };
        match node {
            Node::BooleanKind(_)
            | Node::NumberKind(_)
            | Node::StringKind(_)
            | Node::ErrorKind(_)
            | Node::EmptyArgKind
            | Node::ArrayKind(_) => {}
            Node::ReferenceKind {
                sheet_index,
                absolute_row,
                absolute_column,
                row: r,
                column: c,
                ..
            } => {
                let (r, c) = (row(*absolute_row, *r), col(*absolute_column, *c));
                self.area(*sheet_index, (r, r), (c, c));
            }
            Node::RangeKind {
                sheet_index,
                absolute_row1,
                absolute_column1,
                row1,
                column1,
                absolute_row2,
                absolute_column2,
                row2,
                column2,
                ..
            } => {
                let (r1, r2) = (row(*absolute_row1, *row1), row(*absolute_row2, *row2));
                let (c1, c2) = (
                    col(*absolute_column1, *column1),
                    col(*absolute_column2, *column2),
                );
                self.area(
                    *sheet_index,
                    (r1.min(r2), r1.max(r2)),
                    (c1.min(c2), c1.max(c2)),
                );
            }
            Node::WrongReferenceKind { .. } | Node::WrongRangeKind { .. } => {
                self.found.push((Rule::BadReference, None));
            }
            // `X:Y` is the box around both sides, cells between them included.
            Node::OpRangeKind { left, right } => {
                let start = self.areas.len();
                self.node(left);
                self.node(right);
                let parts = self.areas.split_off(start);
                if let Some(first) = parts.first() {
                    if parts.iter().any(|a| a.tab != first.tab) {
                        self.found.push((Rule::BadReference, None));
                    } else {
                        self.areas.push(parts.iter().fold(*first, |b, a| Area {
                            tab: b.tab,
                            rows: (b.rows.0.min(a.rows.0), b.rows.1.max(a.rows.1)),
                            columns: (b.columns.0.min(a.columns.0), b.columns.1.max(a.columns.1)),
                        }));
                    }
                }
            }
            Node::OpConcatenateKind { left, right }
            | Node::OpSumKind { left, right, .. }
            | Node::OpProductKind { left, right, .. }
            | Node::OpPowerKind { left, right }
            | Node::CompareKind { left, right, .. } => {
                self.node(left);
                self.node(right);
            }
            Node::UnaryKind { right, .. } => self.node(right),
            Node::ImplicitIntersection { child, .. } | Node::SpillRangeOperator { child } => {
                self.node(child)
            }
            Node::FunctionKind { kind, args } => {
                let name = kind.to_localized_name(get_default_language());
                if FUNCTIONS.binary_search(&name.as_str()).is_err() {
                    self.found
                        .push((Rule::FunctionNotAllowed, Some(format!("`{name}`"))));
                }
                if name == "LET" {
                    self.let_(args);
                } else {
                    args.iter().for_each(|a| self.node(a));
                }
            }
            Node::LambdaDefKind { .. } | Node::LambdaCallKind { .. } => {
                self.found
                    .push((Rule::FunctionNotAllowed, Some("`LAMBDA`".to_owned())));
            }
            Node::NamedFunctionKind { args, .. } => {
                self.found.push((Rule::UnknownFunction, None));
                args.iter().for_each(|a| self.node(a));
            }
            // A name is known only where `LET` binds it; defined names and tables, which a
            // workbook doesn't have yet, are unknown.
            Node::NamedVariableKind { name, .. } if self.scope.contains(&name.to_uppercase()) => {}
            Node::NamedVariableKind { .. } | Node::DefinedNameKind(_) | Node::TableNameKind(_) => {
                self.found.push((Rule::UnknownName, None))
            }
            Node::ParseErrorKind { position, .. } => {
                self.found.push((
                    Rule::FormulaSyntax,
                    Some(format!("at character {}", position + 1)),
                ));
            }
        }
    }

    /// `LET(name, value, ..., body)`: each value and the body see the names bound before them.
    fn let_(&mut self, args: &[Node]) {
        let outer = self.scope.len();
        let (body, pairs) = match args.split_last() {
            Some((body, pairs)) if !pairs.is_empty() && pairs.len() % 2 == 0 => (body, pairs),
            _ => {
                self.found.push((Rule::FormulaSyntax, None));
                return;
            }
        };
        for pair in pairs.chunks(2) {
            let Node::NamedVariableKind { name, .. } = &pair[0] else {
                self.found.push((Rule::FormulaSyntax, None));
                break;
            };
            self.node(&pair[1]);
            self.scope.push(name.to_uppercase());
        }
        self.node(body);
        self.scope.truncate(outer);
    }

    fn area(&mut self, tab: u32, rows: (i32, i32), columns: (i32, i32)) {
        push_area(&mut self.areas, &mut self.found, tab, rows, columns);
    }
}

fn push_area(
    areas: &mut Vec<Area>,
    found: &mut Vec<(Rule, Option<String>)>,
    tab: u32,
    rows: (i32, i32),
    columns: (i32, i32),
) {
    if rows.0 < 1 || columns.0 < 1 {
        found.push((Rule::BadReference, None));
        return;
    }
    areas.push(Area {
        tab: tab as usize,
        rows: (rows.0 as u32, rows.1 as u32),
        columns: (columns.0 as u32, columns.1 as u32),
    });
}

/// A tab name Excel accepts: 1 to 31 characters, none of `: \ / ? * [ ]`, no leading or trailing
/// apostrophe, not `History` (reserved by Excel), and no control or invisible characters.
fn valid_tab_name(s: &str) -> bool {
    let n = s.chars().count();
    (1..=MAX_TAB_NAME_CHARS).contains(&n)
        && s.trim() == s
        && !s.starts_with('\'')
        && !s.ends_with('\'')
        && !s.eq_ignore_ascii_case("history")
        && !s.chars().any(|c| {
            matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']')
                || c.is_control()
                || is_format_char(c)
        })
}

/// `B4` as (row 4, column 2); `None` unless it is a plain reference within the caps.
pub fn parse_key(key: &str) -> Option<(u32, u32)> {
    let split = key.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = key.split_at(split);
    if letters.is_empty()
        || letters.len() > 2
        || !letters.bytes().all(|b| b.is_ascii_uppercase())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.len() > 5
    {
        return None;
    }
    let col = letters
        .bytes()
        .fold(0u32, |n, b| n * 26 + u32::from(b - b'A') + 1);
    let row: u32 = digits.parse().ok()?;
    ((1..=MAX_ROWS).contains(&row) && (1..=MAX_COLUMNS).contains(&col)).then_some((row, col))
}

/// The reference of (row, column), both 1-based: (4, 2) is `B4`.
pub fn cell_key(row: u32, col: u32) -> String {
    let mut letters = Vec::new();
    let mut n = col;
    while n > 0 {
        let r = (n - 1) % 26;
        letters.push(char::from(b'A' + r as u8));
        n = (n - 1) / 26;
    }
    letters.iter().rev().collect::<String>() + &row.to_string()
}

/// `YYYY-MM-DD`, optionally followed by `THH:MM` or `THH:MM:SS`, a real day from 1900 to 9999.
fn valid_date(s: &str) -> bool {
    let (date, time) = match s.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let num = |p: &str, len: usize| -> Option<u32> {
        (p.len() == len && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok())?
    };
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Some(y), Some(m), Some(d)) = (num(y, 4), num(m, 2), num(d, 2)) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    if !(1900..=9999).contains(&y) || !(1..=days).contains(&d) {
        return false;
    }
    match time {
        None => true,
        Some(t) => {
            let p: Vec<&str> = t.split(':').collect();
            let ok =
                |i: usize, max: u32| p.get(i).and_then(|x| num(x, 2)).is_some_and(|v| v <= max);
            matches!(p.len(), 2 | 3) && ok(0, 23) && ok(1, 59) && (p.len() == 2 || ok(2, 59))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rows(sheets: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"lang": "en", "title": "Budget", "sheets": sheets})).unwrap()
    }

    fn one(rows_: Value) -> Vec<u8> {
        rows(json!([{"name": "Sheet1", "rows": rows_}]))
    }

    fn codes(r: &Refused) -> Vec<&'static str> {
        r.errors.iter().map(|e| e.rule.code()).collect()
    }

    fn refused(bytes: &[u8]) -> Refused {
        from_rows(bytes, Author::Model).expect_err("refused")
    }

    /// The balance sheet from the design: two years, sections, totals and a check row.
    fn balance_sheet() -> Value {
        json!({
            "lang": "en",
            "title": "Balance sheet",
            "currency": "EUR",
            "sheets": [{
                "name": "Balance sheet",
                "columns": [{"width": 32}, {"width": 14, "format": "currency"}, {"width": 14, "format": "currency"}],
                "freeze": {"rows": 3},
                "styles": {"1": "title", "3": "header", "4": "section", "9": "total", "11": "section", "15": "total", "17": "total"},
                "rows": [
                    ["Balance sheet, 31 December"],
                    [],
                    [null, 2026, 2025],
                    ["Assets"],
                    ["Cash", 120000, 95000],
                    ["Receivables", 84000, 77000],
                    ["Inventory", 61800, 58000],
                    ["Property, plant and equipment", 416000, 430000],
                    ["Total assets", {"f": "SUM(B5:B8)"}, {"f": "=SUM(C5:C8)"}],
                    [],
                    ["Liabilities and equity"],
                    ["Payables", 72000, 70000],
                    ["Loans", 210000, 240000],
                    ["Equity", 399800, 350000],
                    ["Total liabilities and equity", {"f": "SUM(B12:B14)"}, {"f": "SUM(C12:C14)"}],
                    [],
                    ["Check", {"f": "B9-B15"}, {"f": "C9-C15"}],
                    ["Date", {"date": "2026-12-31"}, {"v": 0.05, "format": "percent"}]
                ]
            }]
        })
    }

    #[test]
    fn a_balance_sheet_in_rows_becomes_typed_cells_and_round_trips() {
        let c = from_rows(
            &serde_json::to_vec(&balance_sheet()).unwrap(),
            Author::Model,
        )
        .unwrap();
        let tab = &c.workbook.sheets[0];
        assert_eq!(
            tab.cells["A1"],
            Cell::Text {
                v: "Balance sheet, 31 December".into()
            }
        );
        assert_eq!(
            tab.cells["B3"],
            Cell::Number {
                v: 2026.0,
                fmt: None
            }
        );
        // The leading `=` is dropped.
        assert_eq!(
            tab.cells["C9"],
            Cell::Formula {
                f: "SUM(C5:C8)".into(),
                fmt: None
            }
        );
        assert_eq!(
            tab.cells["B18"],
            Cell::Date {
                v: "2026-12-31".into(),
                fmt: None
            }
        );
        assert_eq!(
            tab.cells["C18"],
            Cell::Number {
                v: 0.05,
                fmt: Some("percent".into())
            }
        );
        // An empty row and a `null` leave no cells.
        assert!(!tab.cells.contains_key("A2") && !tab.cells.contains_key("A3"));
        assert!(c.warnings.is_empty());
        let json = c.to_json();
        let again = check(json.as_bytes(), Author::Model).unwrap();
        assert_eq!(again.to_json(), json);
        assert!(json.contains(r#""schema":"almend.sheet/1""#));
    }

    #[test]
    fn text_that_starts_with_an_equals_sign_stays_text() {
        let c = from_rows(&one(json!([["=SUM(1,2)", "+1", "@x"]])), Author::Model).unwrap();
        assert_eq!(
            c.workbook.sheets[0].cells["A1"],
            Cell::Text {
                v: "=SUM(1,2)".into()
            }
        );
    }

    #[test]
    fn every_listed_function_is_one_ironcalc_runs_and_the_forbidden_ones_are_not_listed() {
        assert!(
            FUNCTIONS.windows(2).all(|w| w[0] < w[1]),
            "sorted and unique"
        );
        let mut p = new_parser_english(vec!["S".into()], vec![], HashMap::new());
        let at = CellReferenceRC {
            sheet: "S".into(),
            row: 1,
            column: 1,
        };
        for name in FUNCTIONS {
            match p.parse(&format!("{name}(1)"), &at) {
                Node::FunctionKind { kind, .. } => {
                    assert_eq!(kind.to_localized_name(get_default_language()), name)
                }
                other => panic!("{name}: {other:?}"),
            }
        }
        for name in [
            "INDIRECT",
            "OFFSET",
            "CELL",
            "INFO",
            "HYPERLINK",
            "ENCODEURL",
            "LAMBDA",
            "BYCOL",
            "BYROW",
            "MAP",
            "REDUCE",
            "SCAN",
            "MAKEARRAY",
            "SEQUENCE",
            "RANDARRAY",
            "MUNIT",
            "EXPAND",
            "REPT",
            "WEBSERVICE",
            "IMAGE",
            "FILTERXML",
            "RTD",
            "STOCKHISTORY",
            "CALL",
        ] {
            assert!(FUNCTIONS.binary_search(&name).is_err(), "{name}");
        }
        for name in [
            "PMT", "NPV", "IRR", "XNPV", "XIRR", "XLOOKUP", "SUMIFS", "TEXT", "EOMONTH", "LET",
            "FILTER",
        ] {
            assert!(FUNCTIONS.binary_search(&name).is_ok(), "{name}");
        }
    }

    #[test]
    fn a_forbidden_function_is_refused_by_name_and_an_unknown_one_without_its_text() {
        for (f, name) in [
            ("INDIRECT(\"A1\")", "INDIRECT"),
            ("OFFSET(A1,1,1)", "OFFSET"),
            ("SUM(SEQUENCE(100000000))", "SEQUENCE"),
            ("INFO(\"osversion\")", "INFO"),
            ("LAMBDA(x,x+1)(2)", "LAMBDA"),
        ] {
            let r = refused(&one(json!([[1, {"f": f}]])));
            assert_eq!(codes(&r), ["function_not_allowed"], "{f}");
            assert!(r.to_string().contains(&format!("`{name}`")), "{r}");
        }
        let r = refused(&one(json!([[1, {"f": "SECRETFN42(A1)"}]])));
        assert_eq!(codes(&r), ["unknown_function"]);
        assert!(!r.to_string().contains("SECRETFN42"), "{r}");
    }

    #[test]
    fn references_must_name_a_tab_here_and_another_workbook_is_refused() {
        let two = rows(json!([
            {"name": "Data", "rows": [[1, 2]]},
            {"name": "Sum up", "rows": [[{"f": "Data!A1+'Data'!B1"}, {"f": "Missing!A1"}, {"f": "[Book1]Data!A1"}]]}
        ]));
        let r = refused(&two);
        assert_eq!(codes(&r), ["bad_reference", "formula_syntax"]);
        assert!(
            r.errors
                .iter()
                .all(|e| e.path.starts_with("sheets[1].cells.")),
            "{r}"
        );
        let ok = rows(json!([
            {"name": "Data", "rows": [[1, 2]]},
            {"name": "Sum up", "rows": [[{"f": "SUM(Data!A1:B1)"}, {"f": "'Data'!A1"}]]}
        ]));
        from_rows(&ok, Author::Model).unwrap();
    }

    #[test]
    fn an_unknown_name_is_refused_but_a_let_variable_is_not() {
        assert_eq!(
            codes(&refused(&one(json!([[{"f": "total*2"}]])))),
            ["unknown_name"]
        );
        from_rows(
            &one(json!([[2, {"f": "LET(x,A1,y,x*2,y+x)"}]])),
            Author::Model,
        )
        .unwrap();
        // A bound name is known only inside its LET, and only after it is bound.
        for f in ["LET(x,1,x)+x", "LET(x,y,y,1,x)"] {
            assert_eq!(
                codes(&refused(&one(json!([[{"f": f}]])))),
                ["unknown_name"],
                "{f}"
            );
        }
    }

    #[test]
    fn a_reference_past_the_data_stops_a_model_and_warns_a_person() {
        let b = one(json!([[1], [2], [{"f": "SUM(A1:A2)+A19"}]]));
        assert_eq!(codes(&refused(&b)), ["reaches_past_data"]);
        let c = from_rows(&b, Author::User).unwrap();
        assert_eq!(c.warnings.len(), 1);
        // A whole column is fine for anyone; outside the caps is wrong for anyone.
        from_rows(
            &one(json!([[1, 5], [2], [{"f": "SUM(B:B)"}]])),
            Author::Model,
        )
        .unwrap();
        let out = one(json!([[{"f": "A20001"}]]));
        assert_eq!(
            codes(&from_rows(&out, Author::User).unwrap_err()),
            ["reference_outside_caps"]
        );
    }

    #[test]
    fn circular_references_are_found_directly_through_chains_ranges_and_tabs() {
        for (name, b) in [
            ("self", one(json!([[{"f": "A1+1"}]]))),
            ("pair", one(json!([[{"f": "B1"}, {"f": "A1"}]]))),
            (
                "range holding itself",
                one(json!([[1], [{"f": "SUM(A1:A3)"}], [3]])),
            ),
            ("whole column", one(json!([[1], [{"f": "SUM(A:A)"}]]))),
            (
                "across tabs",
                rows(json!([
                    {"name": "One", "rows": [[{"f": "Two!A1"}]]},
                    {"name": "Two", "rows": [[{"f": "One!A1*2"}]]}
                ])),
            ),
        ] {
            assert!(codes(&refused(&b)).contains(&"circular"), "{name}");
        }
        // A long chain with no cycle is fine (and the search uses no recursion).
        let chain: Vec<Value> = (0..5_000)
            .map(|i| {
                if i == 0 {
                    json!([1])
                } else {
                    json!([{"f": format!("A{i}+1")}])
                }
            })
            .collect();
        from_rows(&one(Value::Array(chain)), Author::Model).unwrap();
    }

    #[test]
    fn too_many_references_to_check_is_a_typed_refusal() {
        // 2,000 formulas, each over 99 whole columns holding 2,000 more formulas: no cycle, but
        // about 4 million cells to look at.
        let rows_: Vec<Value> = (0..2_000)
            .map(|_| json!([{"f": "COUNT(B:CV)"}, {"f": "1+1"}]))
            .collect();
        let r = from_rows(&one(Value::Array(rows_)), Author::User).unwrap_err();
        assert_eq!(codes(&r), ["too_many_references"]);
    }

    #[test]
    fn a_formula_is_held_to_its_depth_and_operator_caps_before_it_is_parsed() {
        let deep = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
        from_rows(
            &one(json!([[{"f": deep(MAX_FORMULA_DEPTH)}]])),
            Author::Model,
        )
        .unwrap();
        assert_eq!(
            codes(&refused(&one(
                json!([[{"f": deep(MAX_FORMULA_DEPTH + 1)}]])
            ))),
            ["formula_too_deep"]
        );
        let ops = |n: usize| format!("{}1", "-".repeat(n));
        assert_eq!(
            codes(&refused(&one(
                json!([[{"f": ops(MAX_FORMULA_OPERATORS + 1)}]])
            ))),
            ["formula_too_complex"]
        );
        // Brackets inside text or a quoted tab name don't count.
        from_rows(
            &one(json!([[{"f": format!("LEN(\"{}\")", "(".repeat(100))}]])),
            Author::Model,
        )
        .unwrap();
        // The largest formula the caps allow is read whatever the caller's stack.
        let big = format!(
            "{}{}1{}",
            "ABS(".repeat(MAX_FORMULA_DEPTH),
            "-".repeat(MAX_FORMULA_OPERATORS - 1),
            ")".repeat(MAX_FORMULA_DEPTH)
        );
        let bytes = one(json!([[{"f": big}]]));
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || from_rows(&bytes, Author::Model).unwrap())
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn review_cases_ranges_whole_spans_and_long_columns() {
        // `X:Y` spans the box around both sides: C1 lies inside A1:C3.
        for (f, at) in [("SUM(A1:B2:C3)", "C1"), ("SUM(A1:(B2))", "B1")] {
            let mut row: Vec<Value> = vec![json!(1), json!(1), json!(1)];
            let col = if at == "C1" { 2 } else { 1 };
            row[col] = json!({"f": f});
            let b = one(json!([row, [1, 1, 1], [1, 1, 1]]));
            assert!(codes(&refused(&b)).contains(&"circular"), "{f}");
        }
        // Whole columns and rows past the caps, and the whole grid.
        for f in [
            "SUM(ZZ:ZZ)",
            "SUM(30000:30000)",
            "SUM(CW:XFD)",
            "SUM(A:XFD)",
            "SUM(1:1048576)",
        ] {
            let b = one(json!([[1, 1], [{"f": f}]]));
            assert_eq!(
                codes(&from_rows(&b, Author::User).unwrap_err()),
                ["reference_outside_caps"],
                "{f}"
            );
        }
        // Long column letters never reach IronCalc's column arithmetic.
        for f in [
            "$AAAAAAA1",
            "A1:AAAAAAA1",
            "Sheet1!AAAAAAA1",
            "A:AAAAAAA",
            "'Sheet1'!$aaaaaaa$1",
        ] {
            assert_eq!(
                codes(&refused(&one(json!([[1], [{"f": f}]])))),
                ["reference_outside_caps"],
                "{f}"
            );
        }
        // Without a mark IronCalc reads long letters as a name, without arithmetic.
        refused(&one(json!([[1], [{"f": "AAAAAAAAAAAA1+aaaaaaaaaaaa1"}]])));
        // A function after `!`-free text and a quoted tab name with letters are fine.
        from_rows(
            &one(json!([[1], [{"f": "Sheet1!A1+SUM($A$1:A1)+ROUND(1,0)"}]])),
            Author::Model,
        )
        .unwrap();
        // Too many cells in rows stops while converting.
        let wide: Vec<Value> = (0..100).map(|_| json!(1)).collect();
        let rows_: Vec<Value> = (0..1_001).map(|_| Value::Array(wide.clone())).collect();
        assert_eq!(
            codes(&refused(&one(Value::Array(rows_)))),
            ["too_many_cells"]
        );
    }

    #[test]
    fn a_panic_or_a_thread_that_cant_start_is_a_refusal_not_a_crash() {
        assert!(!on_big_stack(|| panic!("the parser fell over")));
        assert!(on_big_stack(|| {}));
    }

    /// Formulas built from the characters that change how IronCalc's lexer reads (quotes,
    /// brackets, marks, letter runs): every one `prescan` lets through parses without a panic or a
    /// stack overflow, in a debug build where IronCalc's integer overflow panics.
    #[test]
    fn whatever_prescan_lets_through_parses_without_a_panic() {
        const PIECES: &[&str] = &[
            "A",
            "B",
            "Z",
            "a",
            "AAAA",
            "ABCDEFGH",
            "abcdefgh",
            "XFD",
            "CV",
            "1",
            "0",
            "20001",
            "1048577",
            "99999999999",
            "$",
            "!",
            ":",
            "'",
            "\"",
            "(",
            ")",
            "{",
            "}",
            "[",
            "]",
            ",",
            ";",
            "+",
            "-",
            "*",
            "^",
            "&",
            "%",
            "@",
            "#",
            "=",
            "<",
            ">",
            " ",
            "SUM(",
            "LET(",
            "INDEX(",
            "Sheet1",
            "'My tab'",
            "_xlfn.",
            "|",
            "é",
            "abcdefgh0",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut formulas = Vec::new();
        for _ in 0..400_000 {
            let n = 1 + next() % 40;
            let f: String = (0..n)
                .map(|_| PIECES[(next() % PIECES.len() as u64) as usize])
                .collect();
            if prescan(&f).is_ok() {
                formulas.push(f);
            }
        }
        for f in [
            "ABCDEFGH:A",
            "A:ABCDEFGH",
            "ABCDEFGH$1",
            "$ABCDEFGH1",
            "Sheet1!ABCDEFGH1",
            "ABCDEFGH!A1",
            "A1:$ABCDEFGH$1",
            "1:ABCDEFGH",
        ] {
            formulas.push(f.to_owned());
        }
        // Each of these reaches IronCalc's column arithmetic with eight letters: refused first.
        for f in [
            "A:ABCDEFGH",
            "ABCDEFGH$1",
            "$ABCDEFGH1",
            "Sheet1!ABCDEFGH1",
            "abcdefgh0$1",
            "abcdefghé0$1",
            "1048577abcdefgh0$1",
            "A1:AVERAGEA(A1)",
            "'My tab'!$abcdefgh$1",
        ] {
            assert_eq!(prescan(f), Err(Rule::ReferenceOutsideCaps), "{f}");
        }
        // A long word elsewhere is not IronCalc's column: still read, and refused as a name.
        for f in ["ABCDEFGH:A", "ABCDEFGH!A1", "AVERAGEA(A1:A2)", "1+abcdefgh"] {
            assert_eq!(prescan(f), Ok(()), "{f}");
        }
        assert!(formulas.len() > 1_000, "{}", formulas.len());
        let ok = on_big_stack(|| {
            let mut p = new_parser_english(
                vec!["Sheet1".into(), "My tab".into()],
                vec![],
                HashMap::new(),
            );
            let at = CellReferenceRC {
                sheet: "Sheet1".into(),
                row: 5,
                column: 5,
            };
            for f in &formulas {
                if prescan(f).is_ok() {
                    let mut walk = Walk {
                        at: &at,
                        areas: Vec::new(),
                        found: Vec::new(),
                        scope: Vec::new(),
                    };
                    walk.node(&p.parse(f, &at));
                }
            }
        });
        if !ok {
            let culprit = formulas.iter().find(|f| {
                !on_big_stack(|| {
                    let mut p = new_parser_english(
                        vec!["Sheet1".into(), "My tab".into()],
                        vec![],
                        HashMap::new(),
                    );
                    let at = CellReferenceRC {
                        sheet: "Sheet1".into(),
                        row: 5,
                        column: 5,
                    };
                    p.parse(f, &at);
                })
            });
            panic!("prescan accepted a formula that made IronCalc panic: {culprit:?}");
        }
    }

    #[test]
    fn review_edges_rows_keys_names_links_and_text() {
        let empty: Vec<Value> = (0..=MAX_ROWS).map(|_| json!([])).collect();
        assert_eq!(
            codes(&refused(&one(Value::Array(empty)))),
            ["too_many_rows"]
        );
        let stored = |key: &str| {
            let w = json!({"schema": SCHEMA, "lang": "en", "title": "T", "sheets": [{"name": "S", "cells": {key: {"t": "number", "v": 1}}}]});
            check(&serde_json::to_vec(&w).unwrap(), Author::User)
        };
        stored("CV20000").unwrap();
        assert_eq!(codes(&stored("A20001").unwrap_err()), ["bad_cell_key"]);
        // Function names in any case and with Excel's `_xlfn.` prefix are checked by IronCalc's
        // own name.
        for f in [
            "sum(A1)",
            "Sum(A1)",
            "_xlfn.XLOOKUP(1,A1:A2,A1:A2)",
            "_xlfn._xlws.FILTER(A1:A2,A1:A2)",
        ] {
            from_rows(&one(json!([[1], [2], [{"f": f}]])), Author::Model).unwrap();
        }
        for f in [
            "indirect(\"A1\")",
            "_xlfn.INDIRECT(\"A1\")",
            "Offset(A1,1,1)",
            "_xlfn.LAMBDA(x,x)(1)",
        ] {
            assert_eq!(
                codes(&refused(&one(json!([[1], [2], [{"f": f}]])))),
                ["function_not_allowed"],
                "{f}"
            );
        }
        // Other workbooks, links and DDE are refused, never read.
        for f in [
            "[1]Sheet1!A1",
            "'[book.xlsx]Sheet1'!A1",
            "'https://evil.example/[a.xlsx]Sheet1'!A1",
            "cmd|'/c calc'!A0",
            "WEBSERVICE(\"https://evil.example\")",
        ] {
            let r = refused(&one(json!([[1], [{"f": f}]])));
            assert!(
                !r.errors.is_empty() && !codes(&r).contains(&"formulas_unchecked"),
                "{f}: {r}"
            );
            assert!(!r.to_string().contains("evil"), "{r}");
        }
        // Text and formulas at their limits.
        from_rows(&one(json!([["x".repeat(MAX_TEXT_CHARS)]])), Author::Model).unwrap();
        assert_eq!(
            codes(&refused(&one(json!([["x".repeat(MAX_TEXT_CHARS + 1)]])))),
            ["text_too_long"]
        );
        let lit = |n: usize| format!("LEN(\"{}\")", "x".repeat(n - 7));
        assert_eq!(lit(MAX_FORMULA_CHARS).len(), MAX_FORMULA_CHARS);
        from_rows(
            &one(json!([[{"f": lit(MAX_FORMULA_CHARS)}]])),
            Author::Model,
        )
        .unwrap();
        assert_eq!(
            codes(&refused(&one(json!([[{"f": lit(MAX_FORMULA_CHARS + 1)}]])))),
            ["formula_too_long"]
        );
    }

    #[test]
    fn tab_names_follow_excels_rules() {
        for bad in [
            "",
            "a:b",
            "a/b",
            "Q?",
            "x*",
            "[x]",
            "'quoted'",
            "History",
            "history",
            &"x".repeat(32),
            " lead",
        ] {
            let r = refused(&rows(json!([{"name": bad, "rows": [[1]]}])));
            assert_eq!(codes(&r), ["bad_tab_name"], "{bad:?}");
        }
        let r = refused(&rows(
            json!([{"name": "Data", "rows": [[1]]}, {"name": "DATA", "rows": [[1]]}]),
        ));
        assert_eq!(codes(&r), ["duplicate_tab_name"]);
        from_rows(
            &rows(json!([{"name": "Q4 2026 (EUR)", "rows": [[1]]}])),
            Author::Model,
        )
        .unwrap();
    }

    #[test]
    fn dates_formats_and_cell_objects_are_checked() {
        for d in [
            "2026-02-29",
            "1899-12-31",
            "2026-13-01",
            "26-01-01",
            "2026-01-01T24:00",
            "2026-1-1",
        ] {
            assert_eq!(
                codes(&refused(&one(json!([[{"date": d}]])))),
                ["bad_date"],
                "{d}"
            );
        }
        for d in [
            "2024-02-29",
            "1900-01-01",
            "2026-12-31T09:30",
            "2026-12-31T23:59:59",
        ] {
            from_rows(&one(json!([[{"date": d}]])), Author::Model).unwrap();
        }
        assert_eq!(
            codes(&refused(&one(json!([[{"v": 1, "format": ""}]])))),
            ["bad_format"]
        );
        from_rows(
            &one(json!([[{"v": 1, "format": "#,##0.00;[Red]-#,##0.00"}]])),
            Author::Model,
        )
        .unwrap();
        assert_eq!(
            codes(&refused(&one(json!([[{"v": "x", "format": "percent"}]])))),
            ["format_on_text"]
        );
        assert_eq!(
            codes(&refused(&one(json!([[{"f": "1", "v": 2}]])))),
            ["cell_needs_one_value"]
        );
        assert_eq!(codes(&refused(&one(json!([[""]])))), ["empty_text"]);
        assert_eq!(codes(&refused(&one(json!([["a\u{202e}b"]])))), ["bad_text"]);
        from_rows(&one(json!([["two\nlines"]])), Author::Model).unwrap();
    }

    #[test]
    fn caps_on_tabs_rows_columns_and_cells_are_refused_never_cut() {
        let tabs: Vec<Value> = (0..=MAX_TABS)
            .map(|i| json!({"name": format!("T{i}"), "rows": [[1]]}))
            .collect();
        assert_eq!(
            codes(&refused(&rows(Value::Array(tabs)))),
            ["too_many_tabs"]
        );
        let wide: Vec<Value> = (0..=MAX_COLUMNS).map(|_| json!(1)).collect();
        assert_eq!(codes(&refused(&one(json!([wide]))))[0], "too_many_columns");
        let stored = json!({"schema": SCHEMA, "lang": "en", "title": "T", "sheets": [{"name": "S", "cells": {"CW1": {"t": "number", "v": 1}}}]});
        assert_eq!(
            codes(&check(&serde_json::to_vec(&stored).unwrap(), Author::User).unwrap_err()),
            ["bad_cell_key"]
        );
        let many: BTreeMap<String, Value> = (1..=MAX_CELLS as u32 + 1)
            .map(|i| {
                (
                    cell_key((i - 1) / 50 + 1, (i - 1) % 50 + 1),
                    json!({"t": "number", "v": 1}),
                )
            })
            .collect();
        let stored = json!({"schema": SCHEMA, "lang": "en", "title": "T", "sheets": [{"name": "S", "cells": many}]});
        assert_eq!(
            codes(&check(&serde_json::to_vec(&stored).unwrap(), Author::User).unwrap_err()),
            ["too_many_cells"]
        );
    }

    #[test]
    fn the_schema_says_which_build_can_read_it() {
        let w = |schema: &str| {
            serde_json::to_vec(&json!({"schema": schema, "lang": "en", "title": "T", "sheets": [{"name": "S", "cells": {}}]})).unwrap()
        };
        assert_eq!(
            codes(&check(&w("almend.sheet/2"), Author::User).unwrap_err()),
            ["newer_schema"]
        );
        assert_eq!(
            codes(&check(&w("almend.doc/1"), Author::User).unwrap_err()),
            ["unknown_schema"]
        );
        check(&w(SCHEMA), Author::User).unwrap();
    }

    #[test]
    fn a_wrong_shape_names_the_tab_and_cell_but_never_repeats_text() {
        let stored = json!({"schema": SCHEMA, "lang": "en", "title": "T", "sheets": [{"name": "S", "cells": {"B2": {"t": "number", "v": "SECRET-7"}}}]});
        let r = check(&serde_json::to_vec(&stored).unwrap(), Author::User).unwrap_err();
        assert_eq!(codes(&r), ["wrong_shape"]);
        assert_eq!(r.errors[0].path, "sheets[0].cells.B2");
        assert!(!r.to_string().contains("SECRET-7"), "{r}");
        let r = refused(&one(json!([[1, ["SECRET-8"]]])));
        assert_eq!(r.errors[0].path, "sheets[0].rows[0]");
        assert!(!r.to_string().contains("SECRET-8"), "{r}");
        // No refusal repeats a formula's text either.
        let r = refused(&one(json!([[{"f": "SUM(\"SECRET-9\""}]])));
        assert!(!r.to_string().contains("SECRET-9"), "{r}");
    }

    #[test]
    fn keys_and_references_convert_both_ways() {
        for (row, col, key) in [
            (1, 1, "A1"),
            (4, 2, "B4"),
            (20_000, 26, "Z20000"),
            (1, 27, "AA1"),
            (1, 100, "CV1"),
        ] {
            assert_eq!(cell_key(row, col), key);
            assert_eq!(parse_key(key), Some((row, col)));
        }
        for bad in [
            "", "A", "1", "A0", "a1", "A01", "CW1", "A20001", "$A$1", "AAA1",
        ] {
            assert_eq!(parse_key(bad), None, "{bad}");
        }
    }
}

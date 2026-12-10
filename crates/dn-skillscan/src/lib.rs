//! A static scanner for skills and tool definitions (ADR-0023), ported from NVIDIA
//! SkillSpector (Apache-2.0; see `NOTICE`).
//!
//! It reads local files only: no network, no subprocesses. It's defence in depth: a skill
//! that passes still runs sandboxed and still asks (ADR-0021). A scan that couldn't read or
//! match everything says so in its [`Coverage`], and the band and [`Report::gate`] count
//! that against the skill; it never passes as "nothing found".
//!
//! This first part has the rule format, the pattern engine with its limits, safe reading of
//! a skill folder, the scoring and the JSON report, with the prompt-injection rules P1, P3
//! and P4. The other families, the tree-sitter analyses, SARIF and `dn skill scan` come in
//! later parts (ADR-0023, "Plan").

mod engine;
mod input;
pub mod limits;
mod normalize;
pub mod rules;
mod score;
pub mod surface;
mod text;

pub use limits::Limits;
pub use rules::{RuleError, Ruleset};

use serde::{Deserialize, Serialize};
use std::path::Path;

/// This scanner's version. Results and overrides are kept by it and the ruleset hash.
pub const SCANNER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The JSON report's format. A breaking change gets a new number.
pub const REPORT_SCHEMA: &str = "dn-skillscan/1";

/// A finding's severity, ordered from least to most severe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

/// What to do with a skill, from its score and coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// Score 0–20.
    Safe,
    /// Score 21–50: install after the person reads the findings and confirms.
    Caution,
    /// Score 51 and over.
    DoNotInstall,
}

impl Band {
    pub fn of(score: u32) -> Self {
        match score {
            0..=20 => Self::Safe,
            21..=50 => Self::Caution,
            _ => Self::DoNotInstall,
        }
    }
}

/// One match of one rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub title: String,
    pub family: String,
    pub severity: Severity,
    pub confidence: f64,
    /// Path inside the scanned skill, `/`-separated.
    pub file: String,
    /// 1-based.
    pub line: usize,
    /// The matched text, cleaned of control and hidden characters, at most 200 characters.
    pub evidence: String,
    /// Up to three lines around it, cleaned, at most 1,000 characters.
    pub context: String,
    /// Found only in the normalised view (lookalike or invisible characters, ADR-0023 §2).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub normalized: bool,
}

/// Why a file wasn't (fully) read or matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    /// Longer than [`Limits::max_file_bytes`]; scanned up to it.
    TooLarge,
    /// The skill's files together passed [`Limits::max_total_bytes`]; not read.
    TotalBytes,
    /// Past [`Limits::max_entries`]; not read.
    EntryCount,
    /// Deeper than [`Limits::max_depth`]; not read.
    Depth,
    /// Its patterns ran out of [`Limits::file_budget`].
    TimeBudget,
    /// A pattern stopped at [`Limits::backtrack_limit`].
    BacktrackLimit,
    /// It had [`Limits::max_findings_per_file`] findings; the rest wasn't matched.
    FindingLimit,
    /// A symbolic link: never followed.
    Symlink,
    /// Not a regular file or folder (a device, pipe or socket).
    SpecialFile,
    /// It changed between listing and reading.
    Changed,
    /// It couldn't be read.
    ReadError,
    /// A binary that can run: its contents can't be checked.
    Binary,
}

/// How much of one file was checked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileCoverage {
    pub path: String,
    pub executable: bool,
    /// A gap here blocks install (instructions, scripts, hooks, settings).
    pub critical: bool,
    /// What kept it from being fully checked; empty when it was.
    pub gaps: Vec<Gap>,
}

/// How much of the skill was checked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    /// Every file fully read and every pattern fully matched.
    pub complete: bool,
    pub files: Vec<FileCoverage>,
    /// Binary files in a passive format (images, fonts, audio): matched only as lossy text,
    /// and not a gap. Their findings count like any other.
    pub skipped_binary: Vec<String>,
}

impl Coverage {
    /// A file with a gap that blocks install.
    pub fn critical_gap(&self) -> bool {
        self.files.iter().any(|f| f.critical && !f.gaps.is_empty())
    }
}

/// The result of one scan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub scanner_version: String,
    pub ruleset_hash: String,
    /// 0–100.
    pub score: u32,
    pub band: Band,
    /// The most severe finding, if any.
    pub max_severity: Option<Severity>,
    pub findings: Vec<Finding>,
    pub coverage: Coverage,
}

impl Report {
    /// Whether the skill fails a gate at `fail_on` (ADR-0023 §7): a finding at or above it,
    /// the Do not install band, or incomplete coverage.
    pub fn gate(&self, fail_on: Severity) -> bool {
        self.max_severity.is_some_and(|s| s >= fail_on)
            || self.band == Band::DoNotInstall
            || !self.coverage.complete
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a report always serialises")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// The path to scan is itself a symbolic link, or isn't a file or folder.
    #[error("{0}")]
    Target(String),
    #[error("couldn't read {path}: {message}")]
    Io { path: String, message: String },
}

/// Scans a skill folder or a single file at `path`.
pub fn scan_path(ruleset: &Ruleset, path: &Path, limits: &Limits) -> Result<Report, ScanError> {
    let files = input::read_tree(path, limits)?;
    Ok(finish(ruleset, files, limits))
}

/// Scans text that isn't on disk, such as a tool server's description, under `name`.
pub fn scan_text(ruleset: &Ruleset, name: &str, text: &str, limits: &Limits) -> Report {
    let file = input::File::text(name, text, limits);
    finish(ruleset, input::Tree::single(file), limits)
}

fn finish(ruleset: &Ruleset, tree: input::Tree, limits: &Limits) -> Report {
    let mut findings = Vec::new();
    let mut coverage = Coverage {
        complete: true,
        files: Vec::with_capacity(tree.files.len()),
        skipped_binary: tree.skipped_binary,
    };
    for mut file in tree.files {
        // Every reading of the file is matched; a finding the second reading repeats from
        // the first isn't counted twice.
        let mut first: std::collections::HashSet<(String, String)> = Default::default();
        for (i, text) in [&file.text, &file.also].into_iter().enumerate() {
            let Some(text) = text else { continue };
            let (found, gaps) = engine::scan(ruleset, &file.path, text, limits);
            for f in found {
                let key = (f.rule_id.clone(), f.evidence.clone());
                if i == 0 {
                    first.insert(key);
                } else if first.contains(&key) {
                    continue;
                }
                findings.push(f);
            }
            for g in gaps {
                if !file.coverage.gaps.contains(&g) {
                    file.coverage.gaps.push(g);
                }
            }
        }
        coverage.files.push(file.coverage);
    }
    coverage.complete = coverage.files.iter().all(|f| f.gaps.is_empty());
    // Scored in the order the scan made them (files by path, then rules and patterns in
    // their files' order), as upstream scores its analyzers' output; sorted for the report.
    let score = score::score(&findings, &coverage);
    findings.sort_by(|a, b| {
        (&a.file, a.line, &a.rule_id, &a.evidence).cmp(&(&b.file, b.line, &b.rule_id, &b.evidence))
    });
    Report {
        schema: REPORT_SCHEMA.into(),
        scanner_version: SCANNER_VERSION.into(),
        ruleset_hash: ruleset.hash.clone(),
        score,
        band: Band::of(score),
        max_severity: findings.iter().map(|f| f.severity).max(),
        findings,
        coverage,
    }
}

//! The risk score, 0–100.
//!
//! Derived from NVIDIA SkillSpector (Apache-2.0, see `NOTICE`), commit
//! aadffa3c4284877924df1b63e559ec3e8318281c, `src/skillspector/nodes/report.py`,
//! `_compute_risk_score`: points per severity times the finding's confidence, diminishing
//! returns per rule, a 1.3 factor for findings in executable files, a cap at 100.
//! Changed: the coverage floors below replace upstream's per-component floors.

use crate::{Coverage, Finding, Severity};
use std::collections::HashMap;

fn points(s: Severity) -> f64 {
    match s {
        Severity::Critical => 50.0,
        Severity::High => 25.0,
        Severity::Medium => 10.0,
        Severity::Low => 5.0,
    }
}

/// The first three occurrences of a rule count fully, half and a quarter; later ones don't.
const DIMINISHING: [f64; 3] = [1.0, 0.5, 0.25];
const EXECUTABLE_FACTOR: f64 = 1.3;
/// A gap in a file that blocks install puts the score in Do not install (upstream floors
/// unanalysed executables at 51 too).
const CRITICAL_GAP_FLOOR: u32 = 51;
/// A gap elsewhere puts it at least in Caution (ADR-0023 §6).
const GAP_FLOOR: u32 = 21;

/// The score of `findings`, given in the order the scan made them. Within each rule the most
/// severe finding comes first, as upstream sorts them.
pub fn score(findings: &[Finding], coverage: &Coverage) -> u32 {
    let executable: HashMap<&str, bool> = coverage
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.executable))
        .collect();
    let any_executable = coverage.files.iter().any(|f| f.executable);
    let mut ordered: Vec<&Finding> = findings.iter().collect();
    // Stable, like Python's `sorted`: equal keys keep the scan's order.
    ordered.sort_by(|a, b| a.rule_id.cmp(&b.rule_id).then(b.severity.cmp(&a.severity)));
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut total = 0.0;
    for f in ordered {
        let confidence = f.confidence.clamp(0.0, 1.0);
        if confidence <= 0.0 {
            continue;
        }
        let n = seen.entry(f.rule_id.as_str()).or_default();
        let count = *n;
        *n += 1;
        let Some(weight) = DIMINISHING.get(count) else {
            continue;
        };
        let mut contribution = points(f.severity) * weight * confidence;
        if any_executable && executable.get(f.file.as_str()).copied().unwrap_or(false) {
            contribution *= EXECUTABLE_FACTOR;
        }
        total += contribution;
    }
    let floor = if coverage.critical_gap() {
        CRITICAL_GAP_FLOOR
    } else if coverage.files.iter().any(|f| !f.gaps.is_empty()) {
        GAP_FLOOR
    } else {
        0
    };
    // Python's `int()` truncates toward zero.
    (total as u32).max(floor).min(100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileCoverage, Gap};

    fn finding(rule: &str, severity: Severity, confidence: f64, file: &str) -> Finding {
        Finding {
            rule_id: rule.into(),
            title: String::new(),
            family: String::new(),
            severity,
            confidence,
            file: file.into(),
            line: 1,
            evidence: String::new(),
            context: String::new(),
            normalized: false,
        }
    }

    fn files(list: &[(&str, bool, bool, &[Gap])]) -> Coverage {
        Coverage {
            complete: list.iter().all(|f| f.3.is_empty()),
            files: list
                .iter()
                .map(|&(path, executable, critical, gaps)| FileCoverage {
                    path: path.into(),
                    executable,
                    critical,
                    gaps: gaps.to_vec(),
                })
                .collect(),
            skipped_binary: vec![],
        }
    }

    #[test]
    fn points_times_confidence_with_diminishing_returns() {
        let cov = files(&[("SKILL.md", false, true, &[])]);
        let f = vec![
            finding("P1", Severity::High, 0.8, "SKILL.md"),
            finding("P1", Severity::High, 0.8, "SKILL.md"),
            finding("P1", Severity::High, 0.8, "SKILL.md"),
            finding("P1", Severity::High, 0.8, "SKILL.md"),
        ];
        // 25 × 0.8 × (1 + 0.5 + 0.25) = 35; the fourth counts nothing.
        assert_eq!(score(&f, &cov), 35);
        assert_eq!(crate::Band::of(35), crate::Band::Caution);
    }

    #[test]
    fn the_most_severe_occurrence_of_a_rule_gets_the_full_weight() {
        let cov = files(&[("a.md", false, false, &[])]);
        let f = vec![
            finding("X", Severity::Low, 1.0, "a.md"),
            finding("X", Severity::Critical, 1.0, "a.md"),
        ];
        // 50 × 1 + 5 × 0.5 = 52.5 → 52.
        assert_eq!(score(&f, &cov), 52);
    }

    #[test]
    fn executable_files_weigh_more_and_the_score_is_capped() {
        let cov = files(&[("run.sh", true, true, &[]), ("doc.md", false, false, &[])]);
        assert_eq!(
            score(&[finding("P3", Severity::High, 1.0, "run.sh")], &cov),
            32
        );
        assert_eq!(
            score(&[finding("P3", Severity::High, 1.0, "doc.md")], &cov),
            25
        );
        let many: Vec<_> = ["A", "B", "C"]
            .iter()
            .map(|r| finding(r, Severity::Critical, 1.0, "run.sh"))
            .collect();
        assert_eq!(score(&many, &cov), 100);
    }

    #[test]
    fn zero_confidence_counts_nothing_and_doesnt_use_up_a_slot() {
        let cov = files(&[("a.md", false, false, &[])]);
        let f = vec![
            finding("X", Severity::High, 0.0, "a.md"),
            finding("X", Severity::High, 1.0, "a.md"),
        ];
        assert_eq!(score(&f, &cov), 25);
    }

    #[test]
    fn coverage_gaps_raise_the_floor() {
        let critical = files(&[("SKILL.md", false, true, &[Gap::TooLarge])]);
        assert_eq!(score(&[], &critical), 51);
        let other = files(&[("docs/a.md", false, false, &[Gap::TimeBudget])]);
        assert_eq!(score(&[], &other), 21);
        assert_eq!(score(&[], &files(&[("a.md", false, false, &[])])), 0);
    }
}

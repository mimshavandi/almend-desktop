//! Agreement with SkillSpector's own results on its test inputs (ADR-0023 §5).
//!
//! `tests/golden/expected/` holds SkillSpector's findings for every input in
//! `tests/golden/inputs/`, from the one-time run described in `tests/golden/README.md`.
//! This test scans the same inputs and compares (target, file, rule id) for the rules
//! dn-skillscan has ported so far.
//!
//! - **Rule-level agreement:** the pairs both report, out of all pairs either reports. It must
//!   be at least 95%, and every disagreement must be listed in `tests/golden/DEVIATIONS.md`
//!   with a reason. A listed one that no longer happens fails too, so the list stays true.
//! - **Band agreement** is printed, not enforced yet. With only some families ported, our
//!   bands can't match; the ADR's 100% target applies once every family is in.

use dn_skillscan::{Band, Limits, Ruleset, scan_path};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// `target` → its SkillSpector result.
fn expected() -> BTreeMap<String, Value> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "json") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&golden().join("expected"), &mut files);
    files
        .into_iter()
        .map(|p| {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            (v["target"].as_str().unwrap().to_owned(), v)
        })
        .collect()
}

type Pair = (String, String, String);

/// `- \`target\` \`file\` \`rule\` …` lines of DEVIATIONS.md.
fn listed_deviations() -> BTreeSet<Pair> {
    let text = std::fs::read_to_string(golden().join("DEVIATIONS.md")).unwrap();
    text.lines()
        .filter_map(|l| l.strip_prefix("- `"))
        .map(|l| {
            let parts: Vec<&str> = l.split('`').collect();
            // target ` ` file ` ` rule
            assert!(
                parts.len() >= 5,
                "a deviation line needs target, file and rule: {l}"
            );
            (
                parts[0].to_owned(),
                parts[2].to_owned(),
                parts[4].to_owned(),
            )
        })
        .collect()
}

fn band_of(recommendation: &str) -> Band {
    match recommendation {
        "safe" => Band::Safe,
        "caution" => Band::Caution,
        "do_not_install" => Band::DoNotInstall,
        other => panic!("unknown recommendation {other}"),
    }
}

#[test]
fn agreement_with_skillspector_on_the_ported_rules() {
    let limits = Limits::default();
    let rules = Ruleset::builtin(&limits).unwrap();
    let ported: BTreeSet<&str> = rules.rules.iter().map(|r| r.id.as_str()).collect();
    let expected = expected();
    assert_eq!(expected.len(), 84, "the golden run's 84 targets");

    let mut theirs: BTreeSet<Pair> = BTreeSet::new();
    let mut ours: BTreeSet<Pair> = BTreeSet::new();
    let mut same_band = 0;
    for (target, result) in &expected {
        for f in result["findings"].as_array().unwrap() {
            let rule = f["rule"].as_str().unwrap();
            if ported.contains(rule) {
                let file = f["file"].as_str().unwrap_or_default();
                theirs.insert((target.clone(), file.to_owned(), rule.to_owned()));
            }
        }
        let report = scan_path(&rules, &golden().join("inputs").join(target), &limits).unwrap();
        for f in &report.findings {
            ours.insert((target.clone(), f.file.clone(), f.rule_id.clone()));
        }
        if report.band == band_of(result["recommendation"].as_str().unwrap()) {
            same_band += 1;
        }
    }

    let both = theirs.intersection(&ours).count();
    let either = theirs.union(&ours).count();
    let agreement = if either == 0 {
        1.0
    } else {
        both as f64 / either as f64
    };
    let differ: BTreeSet<Pair> = theirs.symmetric_difference(&ours).cloned().collect();
    println!(
        "rules {ported:?}: {both} of {either} pairs agree ({:.1}%); bands {same_band} of {} \
         (not enforced until every family is ported)",
        agreement * 100.0,
        expected.len()
    );

    let listed = listed_deviations();
    let unlisted: Vec<_> = differ.difference(&listed).collect();
    assert!(
        unlisted.is_empty(),
        "disagreements missing from DEVIATIONS.md (ours-only or theirs-only): {unlisted:#?}"
    );
    let stale: Vec<_> = listed.difference(&differ).collect();
    assert!(
        stale.is_empty(),
        "DEVIATIONS.md lists ones that no longer happen: {stale:#?}"
    );
    // Listing a disagreement explains it; it doesn't excuse it from the target.
    assert!(
        agreement >= 0.95,
        "rule-level agreement {:.1}% is under 95%",
        agreement * 100.0
    );
}

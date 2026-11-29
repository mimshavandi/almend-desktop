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

/// Which side reports a pair the other doesn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// Only dn-skillscan.
    Ours,
    /// Only SkillSpector.
    Theirs,
}

/// The `` - `target` `file` `rule` ours|theirs: why `` lines of DEVIATIONS.md.
fn listed_deviations() -> BTreeMap<Pair, Side> {
    parse_deviations(&std::fs::read_to_string(golden().join("DEVIATIONS.md")).unwrap())
}

fn parse_deviations(text: &str) -> BTreeMap<Pair, Side> {
    let mut out = BTreeMap::new();
    for l in text.lines().filter_map(|l| l.strip_prefix("- `")) {
        let parts: Vec<&str> = l.split('`').collect();
        // target ` ` file ` ` rule ` rest
        assert!(
            parts.len() >= 6,
            "a deviation line needs target, file, rule and a side: {l}"
        );
        let side = match parts[5].trim_start().split(':').next().map(str::trim) {
            Some("ours") => Side::Ours,
            Some("theirs") => Side::Theirs,
            _ => panic!("a deviation line must say ours or theirs, then a reason: {l}"),
        };
        let pair = (
            parts[0].to_owned(),
            parts[2].to_owned(),
            parts[4].to_owned(),
        );
        assert!(
            out.insert(pair, side).is_none(),
            "a deviation is listed twice: {l}"
        );
    }
    out
}

/// Listed deviations whose side isn't the one that reports the pair. Each listed pair is in
/// exactly one of ours and theirs (the stale check makes sure).
fn wrong_sides<'a>(listed: &'a BTreeMap<Pair, Side>, ours: &BTreeSet<Pair>) -> Vec<&'a Pair> {
    listed
        .iter()
        .filter(|(pair, side)| {
            let actual = if ours.contains(*pair) {
                Side::Ours
            } else {
                Side::Theirs
            };
            **side != actual
        })
        .map(|(pair, _)| pair)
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
    let unlisted: Vec<_> = differ.iter().filter(|p| !listed.contains_key(*p)).collect();
    assert!(
        unlisted.is_empty(),
        "disagreements missing from DEVIATIONS.md (ours-only or theirs-only): {unlisted:#?}"
    );
    let stale: Vec<_> = listed.keys().filter(|p| !differ.contains(*p)).collect();
    assert!(
        stale.is_empty(),
        "DEVIATIONS.md lists ones that no longer happen: {stale:#?}"
    );
    let wrong = wrong_sides(&listed, &ours);
    assert!(
        wrong.is_empty(),
        "DEVIATIONS.md has the wrong side for: {wrong:#?}"
    );
    // Listing a disagreement explains it; it doesn't excuse it from the target.
    assert!(
        agreement >= 0.95,
        "rule-level agreement {:.1}% is under 95%",
        agreement * 100.0
    );
}

#[test]
fn deviation_lines_say_which_side_and_a_wrong_side_is_caught() {
    let text = "# Deviations\n\nFormat:\n\n    - `target` `file` `rule` ours|theirs: why\n\n\
        - `fixtures/a` `SKILL.md` `P1` ours: the normalised view finds it\n\
        - `patterns/b.txt` `b.txt` `P3` theirs: letter-spacing view not ported\n";
    let listed = parse_deviations(text);
    let a: Pair = ("fixtures/a".into(), "SKILL.md".into(), "P1".into());
    let b: Pair = ("patterns/b.txt".into(), "b.txt".into(), "P3".into());
    assert_eq!(listed.len(), 2, "the indented format line isn't an entry");
    assert_eq!(listed[&a], Side::Ours);
    assert_eq!(listed[&b], Side::Theirs);

    // Right sides: `a` only in ours, `b` only in theirs.
    let ours: BTreeSet<Pair> = [a.clone()].into();
    assert!(wrong_sides(&listed, &ours).is_empty());
    // Swapped: `b` is ours and `a` theirs.
    let ours: BTreeSet<Pair> = [b.clone()].into();
    assert_eq!(wrong_sides(&listed, &ours), [&a, &b]);
}

#[test]
#[should_panic(expected = "must say ours or theirs")]
fn a_deviation_without_a_side_is_refused() {
    parse_deviations("- `t` `f` `P1` because\n");
}

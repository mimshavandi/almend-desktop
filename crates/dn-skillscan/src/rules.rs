//! Rules as data (ADR-0023 §2): YAML files in `rules/`, embedded at build time, compiled
//! once into a [`Ruleset`] whose hash names exactly what was matched.

use crate::{Severity, limits::Limits};
use fancy_regex::{Regex, RegexBuilder};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The built-in rule files, by name. The name and bytes of each go into the ruleset hash.
const BUILTIN: &[(&str, &str)] = &[(
    "prompt_injection.yaml",
    include_str!("../rules/prompt_injection.yaml"),
)];

#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("rule file {file}: {message}")]
    File { file: String, message: String },
    #[error("rule {rule}, pattern {index}: {message}")]
    Pattern {
        rule: String,
        index: usize,
        message: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    family: String,
    upstream: String,
    rules: Vec<RuleDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDef {
    id: String,
    title: String,
    severity: Severity,
    #[serde(default)]
    case_insensitive: bool,
    patterns: Vec<PatternDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternDef {
    re: String,
    confidence: f64,
}

/// One compiled rule.
#[derive(Debug)]
pub struct Rule {
    pub id: String,
    pub title: String,
    pub family: String,
    pub severity: Severity,
    pub patterns: Vec<Pattern>,
}

#[derive(Debug)]
pub struct Pattern {
    pub regex: Regex,
    pub confidence: f64,
}

/// The compiled rules and the hash of their sources.
#[derive(Debug)]
pub struct Ruleset {
    pub rules: Vec<Rule>,
    /// `sha256:` of every rule file's name and bytes, in order. Results and overrides are
    /// kept by it (ADR-0023 §6).
    pub hash: String,
}

impl Ruleset {
    /// The built-in rules, each pattern with `limits.backtrack_limit`.
    pub fn builtin(limits: &Limits) -> Result<Self, RuleError> {
        Self::from_sources(BUILTIN, limits)
    }

    pub(crate) fn from_sources(
        sources: &[(&str, &str)],
        limits: &Limits,
    ) -> Result<Self, RuleError> {
        let mut hasher = Sha256::new();
        let mut rules = Vec::new();
        for (name, text) in sources {
            hasher.update((name.len() as u64).to_be_bytes());
            hasher.update(name.as_bytes());
            hasher.update((text.len() as u64).to_be_bytes());
            hasher.update(text.as_bytes());
            let file: RuleFile = serde_yaml_ng::from_str(text).map_err(|e| RuleError::File {
                file: (*name).to_owned(),
                message: e.to_string(),
            })?;
            if file.upstream.trim().is_empty() {
                return Err(RuleError::File {
                    file: (*name).to_owned(),
                    message: "names no upstream source".into(),
                });
            }
            for def in file.rules {
                rules.push(compile(def, &file.family, limits)?);
            }
        }
        let mut ids: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        ids.sort_unstable();
        if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
            return Err(RuleError::File {
                file: "(all)".into(),
                message: format!("rule id {} is defined twice", w[0]),
            });
        }
        let hex: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let hash = format!("sha256:{hex}");
        Ok(Self { rules, hash })
    }
}

fn compile(def: RuleDef, family: &str, limits: &Limits) -> Result<Rule, RuleError> {
    if def.patterns.is_empty() {
        return Err(RuleError::Pattern {
            rule: def.id,
            index: 0,
            message: "no patterns".into(),
        });
    }
    let mut patterns = Vec::with_capacity(def.patterns.len());
    for (index, p) in def.patterns.into_iter().enumerate() {
        let err = |message: String| RuleError::Pattern {
            rule: def.id.clone(),
            index,
            message,
        };
        if !(p.confidence > 0.0 && p.confidence <= 1.0) {
            return Err(err(format!("confidence {} is not in (0, 1]", p.confidence)));
        }
        let regex = RegexBuilder::new(&p.re)
            .case_insensitive(def.case_insensitive)
            .multi_line(true)
            .backtrack_limit(limits.backtrack_limit)
            .build()
            .map_err(|e| err(e.to_string()))?;
        patterns.push(Pattern {
            regex,
            confidence: p.confidence,
        });
    }
    Ok(Rule {
        id: def.id,
        title: def.title,
        family: family.to_owned(),
        severity: def.severity,
        patterns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_rules_compile_and_have_a_stable_hash() {
        let a = Ruleset::builtin(&Limits::default()).unwrap();
        let b = Ruleset::builtin(&Limits::default()).unwrap();
        assert_eq!(a.hash, b.hash);
        assert!(a.hash.starts_with("sha256:") && a.hash.len() == 7 + 64);
        let ids: Vec<&str> = a.rules.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["P1", "P3", "P4"]);
        assert_eq!(a.rules[0].patterns.len(), 11);
    }

    #[test]
    fn a_changed_rule_file_changes_the_hash() {
        let l = Limits::default();
        let base = "family: f\nupstream: u\nrules:\n  - {id: X1, title: t, severity: low, patterns: [{re: 'a', confidence: 0.5}]}\n";
        let other = base.replace("'a'", "'b'");
        let a = Ruleset::from_sources(&[("f.yaml", base)], &l).unwrap();
        let b = Ruleset::from_sources(&[("f.yaml", &other)], &l).unwrap();
        assert_ne!(a.hash, b.hash);
    }

    #[test]
    fn bad_rule_files_are_refused() {
        let l = Limits::default();
        let bad = [
            "family: f\nupstream: u\nrules:\n  - {id: X1, title: t, severity: low, patterns: [{re: '(', confidence: 0.5}]}\n",
            "family: f\nupstream: u\nrules:\n  - {id: X1, title: t, severity: low, patterns: [{re: 'a', confidence: 1.5}]}\n",
            "family: f\nupstream: u\nrules:\n  - {id: X1, title: t, severity: low, patterns: []}\n",
            "family: f\nupstream: ''\nrules: []\n",
            "family: f\nupstream: u\nrules:\n  - {id: X1, title: t, severity: low, patterns: [{re: 'a', confidence: 0.5}]}\n  - {id: X1, title: t, severity: low, patterns: [{re: 'b', confidence: 0.5}]}\n",
            "family: f\nupstream: u\nextra: 1\nrules: []\n",
        ];
        for text in bad {
            assert!(
                Ruleset::from_sources(&[("f.yaml", text)], &l).is_err(),
                "{text}"
            );
        }
    }
}

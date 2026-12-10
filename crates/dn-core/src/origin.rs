//! Where stored content came from, and how long it may be kept (ADR-0022).
//!
//! Content read from a connected service whose catalogue entry has a data rule (Gmail,
//! Google Calendar, Outlook) is stored with an [`Origins`] set. Everything made from it
//! inherits the set; a sweep removes content whose rule's age has passed, and a
//! revocation removes an origin's content at once. Each storing crate stores the set as
//! JSON in one nullable `origins` column and exports `remove_by_origin` and
//! `origins_present` (design note `docs/design/data-origin.md` §2.2).

use crate::CoreError;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// `mcp:<server_id>` or `plugin:<id>`. Checked when made and when read back, so no quote,
/// backslash or other character can reach SQL or a JSON path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct OriginId(String);

impl OriginId {
    pub fn new(s: &str) -> Result<OriginId, CoreError> {
        if valid_origin_id(s) {
            Ok(OriginId(s.to_owned()))
        } else {
            Err(invalid(format!(
                "`{}` isn't an origin id",
                s.escape_debug()
            )))
        }
    }

    /// The origin of a Connect tool server.
    pub fn mcp(server_id: &str) -> Result<OriginId, CoreError> {
        OriginId::new(&format!("mcp:{server_id}"))
    }

    /// The origin of a built-in connector (`plugin:outlook`).
    pub fn plugin(id: &str) -> Result<OriginId, CoreError> {
        OriginId::new(&format!("plugin:{id}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for OriginId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for OriginId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        OriginId::new(&s).map_err(serde::de::Error::custom)
    }
}

/// `^(mcp|plugin):[A-Za-z0-9_.-]{1,64}$`.
fn valid_origin_id(s: &str) -> bool {
    let Some((kind, rest)) = s.split_once(':') else {
        return false;
    };
    matches!(kind, "mcp" | "plugin")
        && (1..=64).contains(&rest.len())
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn invalid(developer_message: String) -> CoreError {
    CoreError::Capability {
        capability_id: "origin".into(),
        user_message: "Something went wrong reading where data came from.".into(),
        developer_message,
        retryable: false,
        reconnect_required: false,
    }
}

/// One origin's mark on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    /// Grows each time the origin is revoked and connected again (ADR-0022 §3).
    pub generation: u32,
    /// The oldest content from this origin in the row, in sync-clock milliseconds: never
    /// below any time the runtime has seen (design §2.6).
    pub first_at_ms: i64,
}

/// The origins of a row's content. Empty means none, stored as SQL NULL.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Origins(BTreeMap<OriginId, Stamp>);

impl Origins {
    pub fn new() -> Origins {
        Origins::default()
    }

    /// One origin.
    pub fn one(id: OriginId, stamp: Stamp) -> Origins {
        let mut o = Origins::new();
        o.add(id, stamp);
        o
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn get(&self, id: &OriginId) -> Option<Stamp> {
        self.0.get(id).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&OriginId, &Stamp)> {
        self.0.iter()
    }

    /// Adds an origin. If it's there already, the row keeps the older `first_at_ms` and
    /// the **lower** generation: the row holds content of both, and revoking the older
    /// generation must still remove it.
    pub fn add(&mut self, id: OriginId, stamp: Stamp) {
        self.0
            .entry(id)
            .and_modify(|s| {
                s.first_at_ms = s.first_at_ms.min(stamp.first_at_ms);
                s.generation = s.generation.min(stamp.generation);
            })
            .or_insert(stamp);
    }

    /// Content made from both: every origin of either, oldest `first_at_ms` per origin.
    pub fn union(&self, other: &Origins) -> Origins {
        let mut out = self.clone();
        for (id, s) in other.iter() {
            out.add(id.clone(), *s);
        }
        out
    }

    /// Whether `removal` applies to a row with these origins. Matching one origin is
    /// enough: mixed content isn't split (ADR-0022 §2).
    pub fn matches(&self, removal: &Removal) -> bool {
        match removal {
            Removal::Expire { origin, before_ms } => self
                .get(origin)
                .is_some_and(|s| s.first_at_ms <= *before_ms),
            Removal::Revoke {
                origin,
                up_to_generation,
            } => self
                .get(origin)
                .is_some_and(|s| s.generation <= *up_to_generation),
        }
    }

    /// The stored form: JSON, or `None` (SQL NULL) when empty.
    pub fn to_json(&self) -> Option<String> {
        if self.is_empty() {
            None
        } else {
            Some(serde_json::to_string(self).expect("origins serialise"))
        }
    }

    /// Reads the stored form back. A value that isn't a valid set is an error, never an
    /// empty set: content must not lose its origin by a parse failure.
    pub fn from_json(stored: Option<&str>) -> Result<Origins, CoreError> {
        match stored {
            None => Ok(Origins::new()),
            Some(s) => serde_json::from_str(s)
                .map_err(|e| invalid(format!("stored origins aren't valid: {e}"))),
        }
    }
}

/// What an origin's content may do, from its catalogue entry's `data_rules`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Content older than this many days is removed.
    pub max_age_days: Option<u32>,
    /// Disconnecting or revoking access removes the origin's content.
    pub purge_on_revoke: bool,
    /// Sending the content to a cloud model needs the person's consent.
    pub cloud_consent: bool,
}

impl Rule {
    /// The age limit in milliseconds, if any.
    pub fn max_age_ms(&self) -> Option<i64> {
        self.max_age_days
            .map(|d| i64::from(d) * 24 * 60 * 60 * 1000)
    }
}

/// The rule names a catalogue entry's `data_rules` may use.
pub fn rule_named(name: &str) -> Option<Rule> {
    match name {
        // Mail and calendar from Google and Microsoft (#484; owner, 2026-11-29).
        "provider_mail" => Some(Rule {
            max_age_days: Some(30),
            purge_on_revoke: true,
            cloud_consent: true,
        }),
        _ => None,
    }
}

/// Where a chat model runs. Only `Cloud` needs consent for tagged content (ADR-0022 §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locality {
    OnDevice,
    /// An endpoint on this computer or the local network (Ollama on localhost).
    LocalNetwork,
    Cloud,
}

impl Locality {
    pub fn needs_consent(self) -> bool {
        self == Locality::Cloud
    }
}

/// What a storing crate is asked to remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Content of `origin` whose `first_at_ms` is at or before `before_ms` (the runner
    /// passes `now - max_age`, so content exactly `max_age` old goes).
    Expire { origin: OriginId, before_ms: i64 },
    /// Content of `origin` from every generation up to and including `up_to_generation`.
    Revoke {
        origin: OriginId,
        up_to_generation: u32,
    },
}

impl Removal {
    pub fn origin(&self) -> &OriginId {
        match self {
            Removal::Expire { origin, .. } | Removal::Revoke { origin, .. } => origin,
        }
    }

    /// The marker that replaces content removed this way, where a row keeps its place.
    pub fn marker(&self) -> &'static str {
        match self {
            Removal::Expire { .. } => MARKER_EXPIRED,
            Removal::Revoke { .. } => MARKER_REVOKED,
        }
    }
}

pub const MARKER_EXPIRED: &str =
    "Removed: this came from a connected service and is kept for 30 days.";
pub const MARKER_REVOKED: &str = "Removed: the service this came from was disconnected.";

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> OriginId {
        OriginId::new(s).unwrap()
    }

    fn st(generation: u32, first_at_ms: i64) -> Stamp {
        Stamp {
            generation,
            first_at_ms,
        }
    }

    #[test]
    fn origin_ids_are_checked_made_and_read() {
        for ok in [
            "mcp:gmail",
            "plugin:outlook",
            "mcp:a.b_c-1",
            &format!("mcp:{}", "x".repeat(64)),
        ] {
            assert!(OriginId::new(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "gmail",
            "mcp:",
            "file:x",
            "mcp:a\"b",
            "mcp:a\\b",
            "mcp:a b",
            "mcp:a:b",
            "mcp:é",
            &format!("mcp:{}", "x".repeat(65)),
        ] {
            assert!(OriginId::new(bad).is_err(), "{bad}");
        }
        assert_eq!(OriginId::mcp("gmail").unwrap().as_str(), "mcp:gmail");
        assert!(serde_json::from_str::<OriginId>("\"mcp:a\\\"b\"").is_err());
    }

    #[test]
    fn a_set_keeps_the_oldest_time_and_round_trips() {
        let mut o = Origins::one(id("mcp:gmail"), st(1, 500));
        o.add(id("mcp:gmail"), st(2, 900));
        assert_eq!(
            o.get(&id("mcp:gmail")),
            Some(st(1, 500)),
            "revoking generation 1 must still reach it"
        );

        let other = Origins::one(id("plugin:outlook"), st(1, 100))
            .union(&Origins::one(id("mcp:gmail"), st(1, 300)));
        let u = o.union(&other);
        assert_eq!(u.len(), 2);
        assert_eq!(u.get(&id("mcp:gmail")), Some(st(1, 300)));

        let json = u.to_json().unwrap();
        assert_eq!(
            json,
            r#"{"mcp:gmail":{"generation":1,"first_at_ms":300},"plugin:outlook":{"generation":1,"first_at_ms":100}}"#
        );
        assert_eq!(Origins::from_json(Some(&json)).unwrap(), u);
        assert_eq!(Origins::new().to_json(), None);
        assert_eq!(Origins::from_json(None).unwrap(), Origins::new());
        // A damaged value is an error, never "no origins".
        assert!(Origins::from_json(Some("{")).is_err());
        assert!(
            Origins::from_json(Some(r#"{"bad id":{"generation":1,"first_at_ms":1}}"#)).is_err()
        );
        assert!(
            Origins::from_json(Some(r#"{"mcp:x":{"generation":1,"first_at_ms":1,"x":2}}"#))
                .is_err()
        );
    }

    #[test]
    fn removals_match_on_any_one_origin() {
        let mixed = Origins::one(id("mcp:gmail"), st(1, 1_000))
            .union(&Origins::one(id("mcp:notes"), st(3, 5_000)));
        let expire = |o: &str, before_ms| Removal::Expire {
            origin: id(o),
            before_ms,
        };
        let revoke = |o: &str, g| Removal::Revoke {
            origin: id(o),
            up_to_generation: g,
        };
        assert!(!mixed.matches(&expire("mcp:gmail", 999)));
        assert!(
            mixed.matches(&expire("mcp:gmail", 1_000)),
            "exactly max_age old goes"
        );
        assert!(!mixed.matches(&expire("mcp:other", i64::MAX)));
        assert!(mixed.matches(&revoke("mcp:notes", 3)));
        assert!(
            !mixed.matches(&revoke("mcp:notes", 2)),
            "a newer generation stays"
        );
        assert!(!Origins::new().matches(&revoke("mcp:gmail", u32::MAX)));
        // A row that took in a newer generation is still revoked with the older one.
        let mut both = Origins::one(id("mcp:gmail"), st(2, 9_000));
        both.add(id("mcp:gmail"), st(1, 9_500));
        assert!(both.matches(&revoke("mcp:gmail", 1)));
        assert_eq!(expire("mcp:gmail", 1).marker(), MARKER_EXPIRED);
        assert_eq!(revoke("mcp:gmail", 1).marker(), MARKER_REVOKED);
    }

    #[test]
    fn rules() {
        let mail = rule_named("provider_mail").unwrap();
        assert_eq!(mail.max_age_ms(), Some(30 * 24 * 60 * 60 * 1000));
        assert!(mail.purge_on_revoke && mail.cloud_consent);
        assert_eq!(rule_named("anything_else"), None);
        assert!(Locality::Cloud.needs_consent());
        assert!(!Locality::OnDevice.needs_consent() && !Locality::LocalNetwork.needs_consent());
    }
}

//! The app manifest (OML §3): parsing and the checks of OML §3.1.
//!
//! A manifest is refused with `manifest_invalid` when it:
//! - is not I-JSON, or doesn't validate against the specification's JSON Schema
//!   (`manifest.schema.json`, bundled);
//! - uses one capability `id` twice;
//! - has a `long-render` whose `for` names an id not in the manifest, or another
//!   `long-render`;
//! - marks as `required` a capability of a type this host doesn't know (OML §3.2).
//!
//! A capability of an unknown type that isn't required stays in the manifest (its digest
//! covers it) but is left out of matching and grants ([`ValidManifest::left_out`]). A
//! constraint this host doesn't understand is never treated as met ([`crate::matching`]).

use crate::error::{ApiError, ErrorType};
use crate::json;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

/// The specification's manifest schema, unchanged, from
/// `open-model-link@8be5ceee39017029657f440c6c0547d9d0b64e77:schemas/manifest.schema.json`
/// (Apache-2.0, © the Open Model Link authors).
const SCHEMA: &str = include_str!("manifest.schema.json");

/// The largest manifest accepted, in bytes. The schema bounds every field but `constraints`,
/// so this keeps parsing and validation bounded.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// The most characters of a schema error message kept: the validator's messages can quote
/// whole values from the manifest.
const MAX_SCHEMA_MESSAGE_CHARS: usize = 200;

/// The OML capability types of v0.1 (OML §3.2): the types this host knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CapabilityType {
    Chat,
    Vision,
    Embeddings,
    SpeechToText,
    TextToSpeech,
    VoiceClone,
    Image,
    Music,
    LongRender,
}

impl CapabilityType {
    pub const ALL: [CapabilityType; 9] = [
        Self::Chat,
        Self::Vision,
        Self::Embeddings,
        Self::SpeechToText,
        Self::TextToSpeech,
        Self::VoiceClone,
        Self::Image,
        Self::Music,
        Self::LongRender,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Vision => "vision",
            Self::Embeddings => "embeddings",
            Self::SpeechToText => "speech-to-text",
            Self::TextToSpeech => "text-to-speech",
            Self::VoiceClone => "voice-clone",
            Self::Image => "image",
            Self::Music => "music",
            Self::LongRender => "long-render",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// A manifest as the app sent it. Only [`parse_manifest`] makes a [`ValidManifest`] of one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub oml: String,
    pub app: AppInfo,
    pub purpose: String,
    pub capabilities: Vec<Capability>,
}

/// Who the app says it is. Declared by the app, never verified (OML §1.4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub developer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub id: String,
    /// The type as sent; [`Capability::known_type`] reads it.
    #[serde(rename = "type")]
    pub kind: String,
    /// `false` when absent: the specification's default (OML §3.2).
    #[serde(default)]
    pub required: bool,
    pub purpose: String,
    /// Absent and `{}` mean the same: every constraint is optional (OML §3.3).
    #[serde(default)]
    pub constraints: Map<String, Value>,
}

impl Capability {
    pub fn known_type(&self) -> Option<CapabilityType> {
        CapabilityType::parse(&self.kind)
    }
}

/// A manifest that passed every check of OML §3.1, with its canonical form and digest.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidManifest {
    manifest: Manifest,
    canonical: String,
    digest: String,
}

impl ValidManifest {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The RFC 8785 canonical JSON of the manifest, as stored with a grant.
    pub fn canonical_json(&self) -> &str {
        &self.canonical
    }

    /// `SHA-256(JCS(manifest))`, lowercase hex (OML §1.5 `manifest_digest`).
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Capabilities of a type this host doesn't know, not required: left out, and the
    /// approval screen says so (OML §3.2).
    pub fn left_out(&self) -> impl Iterator<Item = &Capability> {
        self.manifest
            .capabilities
            .iter()
            .filter(|c| c.known_type().is_none())
    }
}

/// Why a manifest was refused. Every variant is `manifest_invalid` (OML §4.9), with
/// [`ManifestError::pointer`] as `param`.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ManifestError {
    #[error("the manifest is over {max} bytes")]
    TooLarge { max: usize },
    #[error("the manifest is not I-JSON: {0}")]
    NotIJson(String),
    #[error("the manifest breaks the schema at {pointer}: {message}")]
    Schema { pointer: String, message: String },
    #[error("capability id `{id}` is used more than once")]
    DuplicateId { pointer: String, id: String },
    #[error("long-render `for` names `{target}`, which is not a capability in the manifest")]
    LongRenderUnknownTarget { pointer: String, target: String },
    #[error("long-render `for` names `{target}`, which is another long-render")]
    LongRenderTargetsLongRender { pointer: String, target: String },
    #[error("capability `{id}` is required but its type `{kind}` is unknown to this host")]
    RequiredUnknownType {
        pointer: String,
        id: String,
        kind: String,
    },
}

impl ManifestError {
    /// A JSON Pointer into the manifest at the problem, when there is one.
    pub fn pointer(&self) -> Option<&str> {
        match self {
            Self::TooLarge { .. } | Self::NotIJson(_) => None,
            Self::Schema { pointer, .. }
            | Self::DuplicateId { pointer, .. }
            | Self::LongRenderUnknownTarget { pointer, .. }
            | Self::LongRenderTargetsLongRender { pointer, .. }
            | Self::RequiredUnknownType { pointer, .. } => Some(pointer),
        }
    }
}

impl From<&ManifestError> for ApiError {
    fn from(e: &ManifestError) -> Self {
        let err = ApiError::new(ErrorType::ManifestInvalid, e.to_string());
        match e.pointer() {
            Some(p) => err.with_param(p),
            None => err,
        }
    }
}

fn validator() -> &'static jsonschema::Validator {
    static V: OnceLock<jsonschema::Validator> = OnceLock::new();
    V.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("bundled schema is JSON");
        // `format` asserts too, so a manifest `app.url` that isn't a URI is refused.
        jsonschema::options()
            .should_validate_formats(true)
            .build(&schema)
            .expect("bundled schema compiles")
    })
}

/// Parses and checks a manifest (OML §3.1). The first problem found is returned.
pub fn parse_manifest(bytes: &[u8]) -> Result<ValidManifest, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge {
            max: MAX_MANIFEST_BYTES,
        });
    }
    let value = json::parse_i_json(bytes).map_err(ManifestError::NotIJson)?;
    if let Some(e) = validator().iter_errors(&value).next() {
        let pointer = e.instance_path().to_string();
        return Err(ManifestError::Schema {
            pointer: if pointer.is_empty() {
                "/".into()
            } else {
                pointer
            },
            message: crate::error::truncate(&e.to_string(), MAX_SCHEMA_MESSAGE_CHARS),
        });
    }
    // The schema closes every object `Manifest` reads, so this only fails on a mismatch
    // between the two, which the tests would catch.
    let manifest: Manifest =
        serde_json::from_value(value.clone()).map_err(|e| ManifestError::Schema {
            pointer: "/".into(),
            message: e.to_string(),
        })?;
    check_rules(&manifest)?;
    Ok(ValidManifest {
        canonical: json::canonical(&value),
        digest: json::digest_hex(&value),
        manifest,
    })
}

/// The rules of OML §3.1 the schema can't express.
fn check_rules(m: &Manifest) -> Result<(), ManifestError> {
    let mut seen = HashSet::new();
    for (i, c) in m.capabilities.iter().enumerate() {
        if !seen.insert(c.id.as_str()) {
            return Err(ManifestError::DuplicateId {
                pointer: format!("/capabilities/{i}/id"),
                id: c.id.clone(),
            });
        }
    }
    for (i, c) in m.capabilities.iter().enumerate() {
        match c.known_type() {
            None if c.required => {
                return Err(ManifestError::RequiredUnknownType {
                    pointer: format!("/capabilities/{i}/type"),
                    id: c.id.clone(),
                    kind: c.kind.clone(),
                });
            }
            Some(CapabilityType::LongRender) => {
                // The schema makes `for` a required, non-empty array of ids.
                let targets = c
                    .constraints
                    .get("for")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                for (j, t) in targets.enumerate() {
                    let t = t.as_str().unwrap_or_default();
                    let pointer = format!("/capabilities/{i}/constraints/for/{j}");
                    match m.capabilities.iter().find(|o| o.id == t) {
                        None => {
                            return Err(ManifestError::LongRenderUnknownTarget {
                                pointer,
                                target: t.into(),
                            });
                        }
                        Some(o) if o.known_type() == Some(CapabilityType::LongRender) => {
                            return Err(ManifestError::LongRenderTargetsLongRender {
                                pointer,
                                target: t.into(),
                            });
                        }
                        Some(_) => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// The "Pocket Notes" example of OML §3.1 (open-model-link, branch
    /// framing-phones-to-engines, spec/03-manifest.md).
    pub(crate) const POCKET_NOTES: &str = r#"{
  "oml": "0.1",
  "app": {
    "name": "Pocket Notes",
    "developer": "Example Studio",
    "version": "1.4.0",
    "url": "https://example.com/pocket-notes"
  },
  "purpose": "Answers questions about your notes and drafts replies, using the models on your computer.",
  "capabilities": [
    {
      "id": "assistant",
      "type": "chat",
      "required": true,
      "purpose": "Answers questions and drafts text.",
      "constraints": { "languages": ["en", "de"], "min_context_tokens": 16000 }
    },
    {
      "id": "search",
      "type": "embeddings",
      "required": false,
      "purpose": "Finds the notes that match your question.",
      "constraints": { "min_input_tokens": 512 }
    },
    {
      "id": "digest",
      "type": "long-render",
      "required": false,
      "purpose": "Summarises a whole notebook while your computer is idle.",
      "constraints": { "for": ["assistant"], "max_job_hours": 2 }
    }
  ]
}"#;

    pub(crate) fn pocket_notes() -> Value {
        serde_json::from_str(POCKET_NOTES).unwrap()
    }

    fn parse(v: &Value) -> Result<ValidManifest, ManifestError> {
        parse_manifest(v.to_string().as_bytes())
    }

    #[test]
    fn the_spec_example_is_valid() {
        let m = parse_manifest(POCKET_NOTES.as_bytes()).unwrap();
        assert_eq!(m.manifest().app.name, "Pocket Notes");
        assert_eq!(m.manifest().capabilities.len(), 3);
        assert_eq!(
            m.manifest().capabilities[2].known_type(),
            Some(CapabilityType::LongRender)
        );
        assert_eq!(m.left_out().count(), 0);
        assert_eq!(m.digest().len(), 64);
        // The digest is over the canonical form, so spacing and key order don't matter.
        assert_eq!(parse(&pocket_notes()).unwrap().digest(), m.digest());
    }

    #[test]
    fn schema_problems_are_refused_with_a_pointer() {
        type Edit = Box<dyn Fn(&mut Value)>;
        let cases: Vec<(Edit, &str)> = vec![
            (Box::new(|v| v["oml"] = json!("0.2")), "/oml"),
            (
                Box::new(|v| {
                    v.as_object_mut().unwrap().remove("purpose");
                }),
                "/",
            ),
            (Box::new(|v| v["extra"] = json!(1)), "/"),
            (Box::new(|v| v["app"]["name"] = json!("")), "/app/name"),
            (
                Box::new(|v| v["app"]["url"] = json!("http://example.com")),
                "/app/url",
            ),
            (Box::new(|v| v["capabilities"] = json!([])), "/capabilities"),
            (
                Box::new(|v| v["capabilities"][0]["id"] = json!("has space")),
                "/capabilities/0/id",
            ),
            (
                Box::new(|v| v["capabilities"][0]["colour"] = json!("red")),
                "/capabilities/0",
            ),
            (
                Box::new(|v| {
                    v["capabilities"][0]["constraints"]["min_context_tokens"] = json!("lots")
                }),
                "/capabilities/0/constraints/min_context_tokens",
            ),
            (
                Box::new(|v| v["capabilities"][0]["constraints"]["languages"] = json!(["e n"])),
                "/capabilities/0/constraints/languages/0",
            ),
            (
                Box::new(|v| {
                    v["capabilities"][2]["constraints"]
                        .as_object_mut()
                        .unwrap()
                        .remove("for");
                }),
                "/capabilities/2/constraints",
            ),
        ];
        for (edit, pointer) in cases {
            let mut v = pocket_notes();
            edit(&mut v);
            match parse(&v) {
                Err(ManifestError::Schema { pointer: p, .. }) => assert_eq!(p, pointer, "{v}"),
                other => panic!("expected a schema error at {pointer}, got {other:?}"),
            }
        }
    }

    #[test]
    fn non_i_json_is_refused() {
        let dup = POCKET_NOTES.replacen(
            "\"oml\": \"0.1\",",
            "\"oml\": \"0.1\", \"oml\": \"0.1\",",
            1,
        );
        assert!(matches!(
            parse_manifest(dup.as_bytes()),
            Err(ManifestError::NotIJson(m)) if m.contains("duplicate key `oml`")
        ));
        assert!(matches!(
            parse_manifest(b"not json"),
            Err(ManifestError::NotIJson(_))
        ));
        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["min_context_tokens"] = json!(1u64 << 60);
        assert!(matches!(parse(&v), Err(ManifestError::NotIJson(_))));
    }

    #[test]
    fn oversized_manifests_and_long_messages_are_bounded() {
        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["pad"] = json!("x".repeat(MAX_MANIFEST_BYTES));
        let e = parse(&v).unwrap_err();
        assert_eq!(
            e,
            ManifestError::TooLarge {
                max: MAX_MANIFEST_BYTES
            }
        );
        assert_eq!(
            ApiError::from(&e).body()["error"]["type"],
            "manifest_invalid"
        );

        let mut v = pocket_notes();
        v["purpose"] = json!("y".repeat(5_000));
        match parse(&v) {
            Err(ManifestError::Schema { pointer, message }) => {
                assert_eq!(pointer, "/purpose");
                assert!(message.chars().count() <= MAX_SCHEMA_MESSAGE_CHARS + 1);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let mut v = pocket_notes();
        v["capabilities"][1]["id"] = json!("assistant");
        assert_eq!(
            parse(&v),
            Err(ManifestError::DuplicateId {
                pointer: "/capabilities/1/id".into(),
                id: "assistant".into()
            })
        );
    }

    #[test]
    fn long_render_for_must_name_another_non_long_render_capability() {
        let mut v = pocket_notes();
        v["capabilities"][2]["constraints"]["for"] = json!(["assistant", "nowhere"]);
        assert_eq!(
            parse(&v),
            Err(ManifestError::LongRenderUnknownTarget {
                pointer: "/capabilities/2/constraints/for/1".into(),
                target: "nowhere".into()
            })
        );

        let mut v = pocket_notes();
        v["capabilities"][2]["constraints"]["for"] = json!(["digest"]);
        assert_eq!(
            parse(&v),
            Err(ManifestError::LongRenderTargetsLongRender {
                pointer: "/capabilities/2/constraints/for/0".into(),
                target: "digest".into()
            })
        );

        let mut v = pocket_notes();
        v["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "other", "type": "long-render", "purpose": "x",
                         "constraints": {"for": ["digest"]}}));
        assert!(matches!(
            parse(&v),
            Err(ManifestError::LongRenderTargetsLongRender { .. })
        ));
    }

    #[test]
    fn unknown_types_are_refused_when_required_and_left_out_otherwise() {
        let extra = json!({"id": "dance", "type": "choreography", "purpose": "Dances.",
                           "constraints": {"style": "tango"}});
        let mut v = pocket_notes();
        v["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(extra.clone());
        let m = parse(&v).unwrap();
        let left: Vec<&str> = m.left_out().map(|c| c.id.as_str()).collect();
        assert_eq!(left, ["dance"]);

        let mut v = pocket_notes();
        let mut required = extra;
        required["required"] = json!(true);
        v["capabilities"].as_array_mut().unwrap().push(required);
        assert_eq!(
            parse(&v),
            Err(ManifestError::RequiredUnknownType {
                pointer: "/capabilities/3/type".into(),
                id: "dance".into(),
                kind: "choreography".into()
            })
        );
    }

    #[test]
    fn unknown_constraints_pass_the_checks_but_are_kept() {
        // The schema leaves constraints open; matching treats this one as not understood.
        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["reasoning_effort"] = json!("high");
        let m = parse(&v).unwrap();
        assert!(
            m.manifest().capabilities[0]
                .constraints
                .contains_key("reasoning_effort")
        );
    }

    #[test]
    fn errors_become_manifest_invalid_with_param() {
        let e = ManifestError::DuplicateId {
            pointer: "/capabilities/1/id".into(),
            id: "a".into(),
        };
        let api = ApiError::from(&e);
        assert_eq!(api.status, 400);
        assert_eq!(api.body()["error"]["type"], "manifest_invalid");
        assert_eq!(api.body()["error"]["param"], "/capabilities/1/id");
    }

    #[test]
    fn every_known_type_round_trips() {
        for t in CapabilityType::ALL {
            assert_eq!(CapabilityType::parse(t.as_str()), Some(t));
        }
        assert_eq!(CapabilityType::parse("Chat"), None);
    }
}

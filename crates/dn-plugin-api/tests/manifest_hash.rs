//! Fixed vectors for the canonical form and the manifest hashes (ADR-0014 §6a). The digests
//! were computed apart from this crate, over the literal bytes below.

use dn_plugin_api::{
    PermissionRequest, PluginId, PluginManifest, canonical_json, manifest_sha256,
    permission_request_sha256,
};
use serde_json::json;

fn hex(b: [u8; 32]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn canon(v: serde_json::Value) -> String {
    String::from_utf8(canonical_json(&v).unwrap()).unwrap()
}

#[test]
fn a_manifest_with_no_permissions() {
    let m = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.2.0");
    let v = serde_json::to_value(&m).unwrap();
    assert_eq!(
        canon(v),
        r#"{"api_major":1,"id":"diary","name":"Diary","permissions":[],"version":"1.2.0"}"#
    );
    assert_eq!(
        hex(manifest_sha256(&m)),
        "2379f67bed8fad29e52146b47495990f253e8a19259c4aa279deb4e5c2a7c841"
    );
}

/// Every permission, a non-ASCII name, a control character, a quote and a backslash.
#[test]
fn a_manifest_with_every_permission() {
    let m = PluginManifest::new(
        PluginId::new("brief").unwrap(),
        "Brïef \u{1}\"\\ 😀",
        "2.0.0",
    )
    .with_permission(PermissionRequest::ChatsRead)
    .with_permission(PermissionRequest::Memory)
    .with_permission(PermissionRequest::KnowledgeSearch)
    .with_permission(PermissionRequest::ToolsCall {
        tools: vec!["mcp.files.*".into(), "mcp.a.b".into()],
    })
    .with_permission(PermissionRequest::Notify)
    .with_permission(PermissionRequest::Network {
        hosts: vec!["api.example.com".into()],
    })
    .with_permission(PermissionRequest::Jobs)
    .with_permission(PermissionRequest::Models);
    let v = serde_json::to_value(&m).unwrap();
    assert_eq!(
        canon(v),
        concat!(
            r#"{"api_major":1,"id":"brief","name":"Brïef \u0001\"\\ 😀","permissions":["#,
            r#"{"permission":"chats_read"},{"permission":"memory"},"#,
            r#"{"permission":"knowledge_search"},"#,
            r#"{"permission":"tools_call","tools":["mcp.files.*","mcp.a.b"]},"#,
            r#"{"permission":"notify"},"#,
            r#"{"hosts":["api.example.com"],"permission":"network"},"#,
            r#"{"permission":"jobs"},{"permission":"models"}],"version":"2.0.0"}"#
        )
    );
    assert_eq!(
        hex(manifest_sha256(&m)),
        "1926df7742e58e1237107bc310836cb3e7769ec5f3319e7d3d6be039ace26441"
    );
    assert_eq!(
        hex(permission_request_sha256(m.api_major, &m.permissions[3])),
        "c6db266447b4821941a13f6f6e88db40a4bd65cdd94919509e952dbe2f1f31df"
    );
}

/// A permission's hash doesn't move when another one is added: a new version that asks for
/// more keeps the earlier answers.
#[test]
fn a_request_hash_does_not_depend_on_the_rest_of_the_manifest() {
    let a = PluginManifest::new(PluginId::new("x").unwrap(), "X", "1")
        .with_permission(PermissionRequest::Jobs);
    let b = a.clone().with_permission(PermissionRequest::Models);
    assert_ne!(manifest_sha256(&a), manifest_sha256(&b));
    assert_eq!(
        permission_request_sha256(a.api_major, &a.permissions[0]),
        permission_request_sha256(b.api_major, &b.permissions[0])
    );
}

/// Keys sort by UTF-16 code units, not code points: U+10000 (a surrogate pair, 0xD800 ..)
/// comes before U+FF5E.
/// The same request under another API major hashes differently.
#[test]
fn a_request_hash_covers_the_api_major() {
    let r = PermissionRequest::Jobs;
    assert_ne!(
        permission_request_sha256(1, &r),
        permission_request_sha256(2, &r)
    );
    assert_eq!(
        canon(json!({"api_major": 1, "request": r})),
        r#"{"api_major":1,"request":{"permission":"jobs"}}"#
    );
}

#[test]
fn keys_sort_by_utf16_code_units() {
    assert_eq!(
        canon(json!({"\u{ff5e}": 1, "\u{10000}": 2, "b": 3, "a": {"z": [], "y": null}})),
        "{\"a\":{\"y\":null,\"z\":[]},\"b\":3,\"\u{10000}\":2,\"\u{ff5e}\":1}"
    );
}

#[test]
fn strings_escape_as_rfc_8785() {
    assert_eq!(
        canon(json!("\u{8}\t\n\u{c}\r\u{1f}\u{7f}/é")),
        "\"\\b\\t\\n\\f\\r\\u001f\u{7f}/é\""
    );
}

#[test]
fn integers_only() {
    assert_eq!(
        canon(json!([
            0,
            -7,
            9007199254740991_i64,
            -9007199254740991_i64,
            true,
            false
        ])),
        "[0,-7,9007199254740991,-9007199254740991,true,false]"
    );
    assert!(canonical_json(&json!(9007199254740992_i64)).is_err());
    assert!(canonical_json(&json!(-9007199254740992_i64)).is_err());
    assert!(canonical_json(&json!(u64::MAX)).is_err());
    assert!(canonical_json(&json!(1.5)).is_err());
    assert!(canonical_json(&json!({"a": [1e3]})).is_err());
}

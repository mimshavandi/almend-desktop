//! A paired Node's add-ons, managed from this computer (ADR-0014 §6a, protocol minor 2).
//!
//! This computer asks the Node for its add-ons, shows what it says, and, when the person
//! decides, signs the choice with this computer's key and sends it once over the paired
//! connection. The Node checks it again and answers; nothing is shown as allowed until the
//! Node says so, and nothing is queued or sent a second time. No signing or canonical-bytes
//! code is here: `dn_addons::signed_consent` builds and signs the message.

use super::{ConsentAnswer, ConsentRequest, PermissionView};
use dn_addons::load::{SignedPermission, SignedScope, parse_scope_for};
use dn_addons::signed_consent::ConsentBody;
use dn_plugin_api::{Permission, PermissionRequest};
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync::transport::NodeAddon;
use serde::Serialize;

/// Who allowed an add-on on the Node, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowedFrom {
    pub device: String,
    /// The signer is no longer on the Node's device list, or the consent no longer holds.
    pub removed: bool,
    /// Unix seconds.
    pub at: i64,
}

/// One add-on of the Node, as a row of the "On ‹Node›" card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeAddonRow {
    pub id: String,
    pub name: String,
    pub version: String,
    /// `running`, `off` or `not_running`.
    pub state: &'static str,
    pub reason: Option<String>,
    pub needs_consent: bool,
    pub has_jobs: bool,
    pub allowed_from: Option<AllowedFrom>,
    pub consent: ConsentRequest,
}

/// What the Node reports about its add-ons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeAddons {
    pub node: String,
    pub addons: Vec<NodeAddonRow>,
}

fn dotted(p: Permission) -> &'static str {
    match p {
        Permission::ChatsRead => "chats.read",
        Permission::Memory => "memory",
        Permission::KnowledgeSearch => "knowledge.search",
        Permission::ToolsCall => "tools.call",
        Permission::Notify => "notify",
        Permission::Network => "network",
        Permission::Jobs => "jobs",
        Permission::Models => "models",
        // A permission this version doesn't know has no row to show.
        _ => "unknown",
    }
}

/// What the Node lists, as the window shows it. A request this version can't read isn't
/// shown and can't be allowed.
pub fn view(node: &str, addons: &[NodeAddon]) -> NodeAddons {
    NodeAddons {
        node: node.to_owned(),
        addons: addons.iter().map(row).collect(),
    }
}

fn row(a: &NodeAddon) -> NodeAddonRow {
    let requests: Vec<(&str, PermissionRequest)> = a
        .permissions
        .iter()
        .filter_map(|r| {
            let req: PermissionRequest = serde_json::from_value(r.request.clone()).ok()?;
            Some((r.request_sha256.as_str(), req))
        })
        .collect();
    let first = a.consent.is_none();
    let permissions = requests
        .iter()
        .filter(|(h, _)| first || a.needs_consent.iter().any(|n| n == h))
        .map(|(_, req)| {
            let (tools, hosts) = match req {
                PermissionRequest::ToolsCall { tools } => (tools.clone(), Vec::new()),
                PermissionRequest::Network { hosts } => (Vec::new(), hosts.clone()),
                _ => (Vec::new(), Vec::new()),
            };
            PermissionView {
                permission: dotted(req.permission()),
                asked: false,
                allowed: false,
                tools,
                hosts,
            }
        })
        .collect();
    let allowed_from = a
        .consent
        .as_ref()
        .filter(|_| a.enabled)
        .map(|c| AllowedFrom {
            device: c
                .signer_name
                .clone()
                .unwrap_or_else(|| "a removed device".into()),
            removed: c.signer_name.is_none() || !c.holds,
            at: c.signed_at.div_euclid(1000),
        });
    let state = if a.not_running.is_some() {
        "not_running"
    } else if a.enabled {
        "running"
    } else {
        "off"
    };
    NodeAddonRow {
        id: a.id.clone(),
        name: a.name.clone(),
        version: a.version.clone(),
        state,
        reason: a.not_running.clone(),
        needs_consent: first || !a.needs_consent.is_empty(),
        has_jobs: requests
            .iter()
            .any(|(_, r)| matches!(r, PermissionRequest::Jobs)),
        allowed_from,
        consent: ConsentRequest {
            id: a.id.clone(),
            name: a.name.clone(),
            version: a.version.clone(),
            first,
            permissions,
        },
    }
}

fn hash(hex: &str) -> Result<[u8; 32], String> {
    let bad = || format!("the Node sent a request hash this app can't read: {hex}");
    if hex.len() != 64 || !hex.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(out)
}

fn nonce(hex: &str) -> Result<[u8; 16], String> {
    let h = hash(&format!("{hex:0<64}"))?;
    let mut n = [0u8; 16];
    n.copy_from_slice(&h[..16]);
    Ok(n)
}

/// The consent for `addon` as the person decided it in the dialog: every request of the
/// add-on's manifest is decided. The ones the dialog asked (`asked`) follow the answer; the
/// others keep what the Node says is in force; whatever neither says is not allowed. Scopes
/// the Node can't hold (models in the cloud, services' content) are never signed here.
pub fn build_consent(
    node: DeviceId,
    keys: &DeviceKeys,
    addon: &NodeAddon,
    asked: &[String],
    answer: &ConsentAnswer,
    signed_at: i64,
    nonce_bytes: [u8; 16],
) -> Result<(Vec<u8>, [u8; 64]), String> {
    let manifest_sha256 = hash(&addon.manifest_sha256)?;
    let replaces = addon.last_nonce.as_deref().map(nonce).transpose()?;
    let mut body = ConsentBody {
        node,
        signer: keys.id(),
        addon: dn_plugin_api::PluginId::new(addon.id.clone())
            .map_err(|e| format!("the Node named an add-on this app can't read: {e}"))?,
        version: addon.version.clone(),
        manifest_sha256,
        enabled: true,
        permissions: Vec::new(),
        origins: Vec::new(),
        signed_at,
        nonce: nonce_bytes,
        replaces,
    };
    for r in &addon.permissions {
        let permission: Permission = serde_json::from_value(serde_json::Value::String(
            r.permission.clone(),
        ))
        .map_err(|_| {
            format!(
                "the Node asked for a permission this app doesn't know: {}",
                r.permission
            )
        })?;
        // What the person was shown is what is signed: the hash must be the one of the
        // request as it was shown, whatever the Node said beside it.
        let shown: PermissionRequest = serde_json::from_value(r.request.clone())
            .map_err(|e| format!("the Node sent a request this app can't read: {e}"))?;
        if shown.permission() != permission
            || hash(&r.request_sha256)?
                != dn_plugin_api::permission_request_sha256(addon.api_major, &shown)
        {
            return Err(format!(
                "the Node's description of its {} request doesn't match its hash, so nothing was signed",
                r.permission
            ));
        }
        let dotted = dotted(permission);
        let in_force = addon
            .allowed
            .iter()
            .find(|x| x.request_sha256 == r.request_sha256);
        let (allowed, scope) = if asked.iter().any(|a| a == dotted) {
            if answer.allowed.iter().any(|a| a == dotted) {
                (true, chosen_scope(permission, answer)?)
            } else {
                (false, unallowed_scope(permission)?)
            }
        } else if let Some(x) = in_force {
            (
                true,
                parse_scope_for(permission, &x.scope).map_err(|e| e.to_string())?,
            )
        } else {
            (false, unallowed_scope(permission)?)
        };
        body.permissions.push((
            permission,
            SignedPermission {
                request_sha256: hash(&r.request_sha256)?,
                allowed,
                scope,
            },
        ));
    }
    body.sign(keys)
}

/// The scope signed beside a permission that isn't allowed: each permission has one signed
/// form of scope even then, and it grants nothing.
fn unallowed_scope(permission: Permission) -> Result<SignedScope, String> {
    let value = match permission {
        Permission::ChatsRead => {
            serde_json::json!({"kind": "chats", "scope": "projects", "projects": []})
        }
        Permission::KnowledgeSearch => serde_json::json!({"kind": "knowledge", "projects": []}),
        Permission::Models => serde_json::json!({"kind": "models", "cloud": false}),
        _ => serde_json::json!({"kind": "none"}),
    };
    parse_scope_for(permission, &value).map_err(|e| e.to_string())
}

/// The scope the person chose for `permission`, in its signed form. Project ids are signed
/// sorted and without repeats, as the Node requires.
fn chosen_scope(permission: Permission, answer: &ConsentAnswer) -> Result<SignedScope, String> {
    let ids = |v: &[dn_core::Id]| {
        let mut ids: Vec<String> = v.iter().map(|i| i.to_string()).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    let value = match permission {
        Permission::ChatsRead if answer.chats_all => {
            serde_json::json!({"kind": "chats", "scope": "all"})
        }
        Permission::ChatsRead => {
            serde_json::json!({"kind": "chats", "scope": "projects", "projects": ids(&answer.chats_projects)})
        }
        Permission::KnowledgeSearch => {
            serde_json::json!({"kind": "knowledge", "projects": ids(&answer.knowledge_projects)})
        }
        // On the Node only a model on the Node itself: cloud needs its own consent.
        Permission::Models => serde_json::json!({"kind": "models", "cloud": false}),
        _ => serde_json::json!({"kind": "none"}),
    };
    parse_scope_for(permission, &value).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_addons::signed_consent::test_util::twin;
    use dn_addons::signed_consent::{VerifyCtx, hex, verify_consent};
    use dn_plugin_api::{manifest_sha256, permission_request_sha256};
    use dn_store::MigrationSet;
    use dn_sync::devices::{DeviceKind, DeviceList};
    use dn_sync::transport::{NodeAllowed, NodeConsent, NodeRequest};

    /// `twin` as a Node lists it: no consent in force.
    fn listed() -> NodeAddon {
        let m = twin();
        let permissions: Vec<NodeRequest> = m
            .permissions
            .iter()
            .map(|r| NodeRequest {
                permission: serde_json::to_value(r.permission())
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned(),
                request_sha256: hex(&permission_request_sha256(m.api_major, r)),
                request: serde_json::to_value(r).unwrap(),
            })
            .collect();
        NodeAddon {
            id: m.id.to_string(),
            name: m.name.clone(),
            version: m.version.clone(),
            api_major: m.api_major,
            manifest_sha256: hex(&manifest_sha256(&m)),
            permissions,
            enabled: false,
            allowed: vec![],
            origins: vec![],
            consent: None,
            last_nonce: None,
            needs_consent: vec![],
            not_running: None,
        }
    }

    struct World {
        conn: dn_store::Connection,
        node: DeviceKeys,
        laptop: DeviceKeys,
    }

    fn world() -> World {
        let conn = dn_store::open_in_memory(&[
            MigrationSet::new("sync", dn_sync::migrations()),
            MigrationSet::new("app_addons", dn_addons::store::migrations()),
        ])
        .unwrap();
        let node = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 0).unwrap();
        DeviceList::add(
            &conn,
            &laptop.public(),
            "Laptop",
            DeviceKind::Desktop,
            None,
            1,
        )
        .unwrap();
        World { conn, node, laptop }
    }

    fn answer(allowed: &[&str]) -> ConsentAnswer {
        ConsentAnswer {
            allowed: allowed.iter().map(|s| (*s).to_owned()).collect(),
            chats_all: true,
            ..Default::default()
        }
    }

    const NOW: i64 = 1_000_000_000;
    const NONCE: [u8; 16] = [7; 16];

    /// What this computer signs is what the Node's own check accepts, and grants exactly
    /// what the person chose: nothing for what wasn't asked or wasn't ticked.
    #[test]
    fn what_is_signed_here_passes_the_nodes_check_and_grants_only_what_was_chosen() {
        let w = world();
        let a = listed();
        let asked: Vec<String> = ["memory", "network", "chats.read"]
            .map(String::from)
            .to_vec();
        let (message, sig) = build_consent(
            w.node.id(),
            &w.laptop,
            &a,
            &asked,
            &answer(&["memory", "chats.read"]),
            NOW - 1_000,
            NONCE,
        )
        .unwrap();
        let m = [twin()];
        let ctx = VerifyCtx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
            addons: &m,
        };
        let verified = verify_consent(&message, &sig, &ctx).expect("the Node accepts it");
        let allowed: Vec<_> = verified
            .grants
            .permissions
            .iter()
            .map(|p| p.allowed)
            .collect();
        // twin asks: memory, network, tools_call, chats_read.
        assert_eq!(allowed, [true, false, false, true]);
        assert!(verified.grants.enabled);
    }

    #[test]
    fn what_the_node_already_has_in_force_is_kept_and_its_last_nonce_replaced() {
        let w = world();
        let mut a = listed();
        // Memory is already allowed; the new version asks about network only.
        let memory = a.permissions[0].request_sha256.clone();
        a.allowed = vec![NodeAllowed {
            request_sha256: memory,
            scope: serde_json::json!({"kind": "none"}),
        }];
        a.last_nonce = Some(hex(&[9; 16]));
        a.consent = Some(NodeConsent {
            signer: w.laptop.id().to_hex(),
            signer_name: Some("Laptop".into()),
            signed_at: 5_000,
            version: "0.9.0".into(),
            manifest_sha256: hex(&[0; 32]),
            nonce: hex(&[9; 16]),
            holds: true,
        });
        let (message, sig) = build_consent(
            w.node.id(),
            &w.laptop,
            &a,
            &["network".to_owned()],
            &answer(&["network"]),
            NOW - 1_000,
            NONCE,
        )
        .unwrap();
        let m = [twin()];
        let ctx = VerifyCtx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
            addons: &m,
        };
        let verified = verify_consent(&message, &sig, &ctx).expect("accepted");
        let allowed: Vec<_> = verified
            .grants
            .permissions
            .iter()
            .map(|p| p.allowed)
            .collect();
        assert_eq!(
            allowed,
            [true, true, false, false],
            "memory kept, network added"
        );
        // `replaces` is the nonce the Node showed.
        let text = String::from_utf8(message).unwrap();
        assert!(text.contains(&hex(&[9; 16])), "{text}");
    }

    #[test]
    fn nothing_is_signed_for_a_request_that_isnt_the_one_its_hash_says() {
        let w = world();
        let mut a = listed();
        // The Node shows memory beside the hash of the network request.
        a.permissions[0].request_sha256 = a.permissions[1].request_sha256.clone();
        let e =
            build_consent(w.node.id(), &w.laptop, &a, &[], &answer(&[]), NOW, NONCE).unwrap_err();
        assert!(e.contains("doesn't match its hash"), "{e}");
    }

    #[test]
    fn nothing_is_signed_from_a_hash_or_nonce_the_node_got_wrong() {
        let w = world();
        let mut a = listed();
        a.manifest_sha256 = "zz".into();
        assert!(build_consent(w.node.id(), &w.laptop, &a, &[], &answer(&[]), NOW, NONCE).is_err());
        let mut a = listed();
        a.permissions[0].request_sha256 = "12".into();
        assert!(build_consent(w.node.id(), &w.laptop, &a, &[], &answer(&[]), NOW, NONCE).is_err());
    }

    #[test]
    fn the_list_shows_what_to_ask_and_who_allowed_it() {
        let mut a = listed();
        let v = view("Home server", std::slice::from_ref(&a));
        let row = &v.addons[0];
        assert!(row.needs_consent && row.consent.first);
        assert_eq!(row.state, "off");
        assert_eq!(row.consent.permissions.len(), 4);
        assert!(row.allowed_from.is_none());
        // Allowed once from a device that has since been removed: it no longer counts.
        a.enabled = true;
        a.consent = Some(NodeConsent {
            signer: "ab".into(),
            signer_name: None,
            signed_at: 1_796_000_000_000,
            version: "1.0.0".into(),
            manifest_sha256: a.manifest_sha256.clone(),
            nonce: hex(&[1; 16]),
            holds: false,
        });
        a.needs_consent = vec![a.permissions[1].request_sha256.clone()];
        let row = &view("Home server", &[a]).addons[0].clone();
        assert_eq!(row.state, "running");
        let from = row.allowed_from.as_ref().unwrap();
        assert!(from.removed);
        assert_eq!(from.at, 1_796_000_000);
        assert!(row.needs_consent && !row.consent.first);
        assert_eq!(
            row.consent.permissions.len(),
            1,
            "only what the consent didn't decide"
        );
        assert_eq!(row.consent.permissions[0].permission, "network");
        assert_eq!(row.consent.permissions[0].hosts, ["api.example.com"]);
    }
}

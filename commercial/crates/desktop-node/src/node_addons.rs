// SPDX-License-Identifier: Elastic-2.0
//! A paired Node's add-ons, managed from this computer (ADR-0014 §6a, protocol minor 2).
//!
//! This computer asks the Node for its add-ons, shows what it says, and, when the person
//! decides, signs the choice with this computer's key and sends it once over the paired
//! connection. The Node checks it again and answers; nothing is shown as allowed until the
//! Node says so, and nothing is queued or sent a second time. No signing or canonical-bytes
//! code is here: `dn_addon_consent::signed_consent` builds and signs the message.

use dn_addon_consent::load::{SignedPermission, SignedScope, parse_scope_for};
use dn_addon_consent::signed_consent::ConsentBody;
use dn_addons::views::{ConsentAnswer, ConsentRequest, PermissionView};
use dn_plugin_api::{Permission, PermissionRequest};
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync::transport::NodeAddon;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;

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
    /// What the dialog lists, to be sent back with the answer.
    pub shown: Shown,
    /// What is in force already, allowed from another computer: the dialog lists it as its
    /// own rows, ticked, and it is signed again only if it is left ticked.
    pub kept: Vec<Kept>,
}

/// An allowed permission the dialog shows beside what is asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub permission: &'static str,
    pub request_sha256: String,
    /// Who allowed it.
    pub from: String,
    /// What it covers, in words: "All chats", "Local models only", "Including cloud models".
    pub scope: String,
    pub tools: Vec<String>,
    pub hosts: Vec<String>,
}

fn scope_words(scope: &SignedScope) -> String {
    match scope {
        SignedScope::Models { cloud: true } => "Including cloud models".into(),
        SignedScope::Models { cloud: false } => "Local models only".into(),
        other => match serde_json::to_value(other) {
            Ok(v) if v["scope"] == "all" => "All chats".into(),
            Ok(v) => match v["projects"].as_array() {
                Some(p) => format!("{} project{}", p.len(), if p.len() == 1 { "" } else { "s" }),
                None => String::new(),
            },
            Err(_) => String::new(),
        },
    }
}

/// What the Node reports about its add-ons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeAddons {
    pub node: String,
    /// Whether the Node has background jobs paused, as it reports (never what was clicked).
    pub jobs_paused: bool,
    pub addons: Vec<NodeAddonRow>,
    /// Set when the Node's connected services couldn't be read: only the ones add-ons already
    /// read are listed.
    pub services_unavailable: Option<String>,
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
/// `servers` are the Connect services the Node has, by id and the name to show.
pub fn view(
    node: &str,
    jobs_paused: bool,
    addons: &[NodeAddon],
    servers: &[(String, String)],
) -> NodeAddons {
    NodeAddons {
        node: node.to_owned(),
        jobs_paused,
        addons: addons.iter().map(|a| row(node, a, servers)).collect(),
        services_unavailable: None,
    }
}

/// The Node's services the add-on's `tools.call` requests reach, to be asked with the rest:
/// ticked when it reads them already (ADR-0022 Amendment A, design AddonServerGrant). A
/// service it reads already is always listed, so it is never dropped unseen: one removed
/// from the Node says so, and one nothing the add-on asks for reaches says it can't be kept.
/// The hash is of the request it would be signed through, none when it can't be kept.
fn origin_rows(
    node: &str,
    a: &NodeAddon,
    requests: &[(&str, PermissionRequest)],
    servers: &[(String, String)],
) -> Vec<(dn_addons::views::OriginView, Option<String>)> {
    let mut out: Vec<(dn_addons::views::OriginView, Option<String>)> = servers
        .iter()
        .filter_map(|(id, service)| {
            let by = requested_by(requests, id)?;
            let origin = format!("mcp:{id}");
            Some((
                dn_addons::views::OriginView {
                    granted: a.origins.contains(&origin),
                    origin,
                    service: service.clone(),
                    note: None,
                    keepable: true,
                },
                Some(by.to_owned()),
            ))
        })
        .collect();
    for origin in &a.origins {
        if out.iter().any(|(o, _)| &o.origin == origin) {
            continue;
        }
        let Some(id) = origin.strip_prefix("mcp:") else {
            continue;
        };
        let by = requested_by(requests, id);
        out.push((
            dn_addons::views::OriginView {
                origin: origin.clone(),
                service: id.to_owned(),
                granted: true,
                note: Some(if by.is_some() {
                    format!("Removed from {node}.")
                } else {
                    "No longer used by this add-on. It is removed when you save.".to_owned()
                }),
                keepable: by.is_some(),
            },
            by.map(str::to_owned),
        ));
    }
    out
}

/// The hash of the add-on's `tools.call` request that reaches tool server `server`'s tools.
fn requested_by<'a>(requests: &[(&'a str, PermissionRequest)], server: &str) -> Option<&'a str> {
    requests.iter().find_map(|(h, r)| match r {
        PermissionRequest::ToolsCall { tools }
            if tools
                .iter()
                .any(|t| dn_addons::views::pattern_reaches(t, server)) =>
        {
            Some(*h)
        }
        _ => None,
    })
}

fn row(node: &str, a: &NodeAddon, servers: &[(String, String)]) -> NodeAddonRow {
    let requests: Vec<(&str, PermissionRequest)> = a
        .permissions
        .iter()
        .filter_map(|r| {
            let req: PermissionRequest = serde_json::from_value(r.request.clone()).ok()?;
            Some((r.request_sha256.as_str(), req))
        })
        .collect();
    let first = a.consent.is_none();
    let asked: Vec<&(&str, PermissionRequest)> = requests
        .iter()
        .filter(|(h, _)| first || a.needs_consent.iter().any(|n| n == h))
        .collect();
    let from = a
        .consent
        .as_ref()
        .and_then(|c| c.signer_name.clone())
        .unwrap_or_else(|| "a removed device".into());
    // Allowed already, by a consent the Node reports, and not asked about again.
    let kept: Vec<(Kept, serde_json::Value)> = if first {
        Vec::new()
    } else {
        requests
            .iter()
            .filter(|(h, _)| !a.needs_consent.iter().any(|n| n == h))
            .filter_map(|(h, req)| {
                let entry = a.allowed.iter().find(|x| x.request_sha256 == *h)?;
                let scope = parse_scope_for(req.permission(), &entry.scope).ok()?;
                let (tools, hosts) = match req {
                    PermissionRequest::ToolsCall { tools } => (tools.clone(), Vec::new()),
                    PermissionRequest::Network { hosts } => (Vec::new(), hosts.clone()),
                    _ => (Vec::new(), Vec::new()),
                };
                Some((
                    Kept {
                        permission: dotted(req.permission()),
                        request_sha256: (*h).to_owned(),
                        from: from.clone(),
                        scope: scope_words(&scope),
                        tools,
                        hosts,
                    },
                    entry.scope.clone(),
                ))
            })
            .collect()
    };
    let origin_rows = origin_rows(node, a, &requests, servers);
    let shown = Shown {
        origins: origin_rows
            .iter()
            .map(|(o, by)| ShownOrigin {
                origin: o.origin.clone(),
                request_sha256: by.clone(),
            })
            .collect(),
        manifest_sha256: a.manifest_sha256.clone(),
        version: a.version.clone(),
        requests: asked
            .iter()
            .map(|(h, req)| ShownRequest {
                permission: dotted(req.permission()).to_owned(),
                request_sha256: (*h).to_owned(),
                kept_scope: None,
            })
            .chain(kept.iter().map(|(k, scope)| ShownRequest {
                permission: k.permission.to_owned(),
                request_sha256: k.request_sha256.clone(),
                kept_scope: Some(scope.clone()),
            }))
            .collect(),
    };
    let kept: Vec<Kept> = kept.into_iter().map(|(k, _)| k).collect();
    let permissions = asked
        .iter()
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
            origins: origin_rows.into_iter().map(|(o, _)| o).collect(),
        },
        shown,
        kept,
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

/// A nonce as the Node writes it: exactly 32 hex characters.
fn nonce(hex: &str) -> Result<[u8; 16], String> {
    let bad = || format!("the Node sent a nonce this app can't read: {hex}");
    if hex.len() != 32 || !hex.is_ascii() {
        return Err(bad());
    }
    let mut n = [0u8; 16];
    for (i, b) in n.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(n)
}

/// What the dialog showed, sent back with the person's answer: the signature covers exactly
/// this and nothing the Node says afterwards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub manifest_sha256: String,
    pub version: String,
    pub requests: Vec<ShownRequest>,
    /// The service rows the dialog listed: only these can be signed.
    #[serde(default)]
    pub origins: Vec<ShownOrigin>,
}

/// A service row of the dialog, and the request it would be signed through (none for a grant
/// nothing asks for any more).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownOrigin {
    pub origin: String,
    pub request_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownRequest {
    /// The permission as the window names it (`network`, `chats.read`).
    pub permission: String,
    pub request_sha256: String,
    /// For what is in force already: the scope that was shown with it, which is signed
    /// again only if the person leaves it ticked, and only if the Node still reports it.
    #[serde(default)]
    pub kept_scope: Option<serde_json::Value>,
}

/// One decision of a consent this computer signed: what the Node reports as in force is
/// carried over only when it is in this record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub request_sha256: String,
    pub allowed: bool,
    pub scope: serde_json::Value,
}

/// The consent as signed, kept so that the next one can carry over what it allowed.
#[derive(Debug)]
pub struct Built {
    pub message: Vec<u8>,
    pub signature: [u8; 64],
    pub decisions: Vec<Decision>,
}

pub fn migrations() -> &'static [&'static str] {
    &["CREATE TABLE app_node_consents (
        addon     TEXT    NOT NULL,
        nonce     TEXT    NOT NULL,
        decisions TEXT    NOT NULL,
        signed_at INTEGER NOT NULL,
        PRIMARY KEY (addon, nonce)
    );"]
}

/// Keeps `decisions` of the consent with `nonce`, and the four latest of each add-on.
pub fn record(
    conn: &rusqlite::Connection,
    addon: &str,
    nonce_hex: &str,
    decisions: &[Decision],
    signed_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO app_node_consents (addon, nonce, decisions, signed_at)
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            addon,
            nonce_hex,
            serde_json::to_string(decisions).unwrap_or_default(),
            signed_at
        ],
    )?;
    conn.execute(
        "DELETE FROM app_node_consents WHERE addon = ?1 AND nonce NOT IN
         (SELECT nonce FROM app_node_consents WHERE addon = ?1 ORDER BY signed_at DESC LIMIT 4)",
        [addon],
    )?;
    Ok(())
}

/// What this computer signed in the consent with `nonce` for `addon`, if it did.
pub fn recorded(
    conn: &rusqlite::Connection,
    addon: &str,
    nonce_hex: &str,
) -> rusqlite::Result<Option<Vec<Decision>>> {
    use rusqlite::OptionalExtension;
    let text: Option<String> = conn
        .query_row(
            "SELECT decisions FROM app_node_consents WHERE addon = ?1 AND nonce = ?2",
            [addon, nonce_hex],
            |r| r.get(0),
        )
        .optional()?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

/// Why nothing was signed because the Node's add-on isn't the one the person was shown.
pub const CHANGED: &str = "The Node's add-on changed since you opened this. Review it again.";

/// The consent for `addon` as the person decided it in the dialog, built from what was
/// **shown** (`shown`) and nothing the Node says now beyond that it is still the same
/// add-on: the same version and manifest, and every shown request still there with the same
/// hash. Every request of the manifest is decided: the shown ones follow the answer (by
/// hash); the others keep what **this computer signed earlier** (`carried`, from its own
/// record of the consent the Node reports in force) and are otherwise not allowed. Nothing
/// the Node reports as allowed is signed, and `cloud: true` never is.
#[allow(clippy::too_many_arguments)]
pub fn build_consent(
    node: DeviceId,
    keys: &DeviceKeys,
    addon: &NodeAddon,
    shown: &Shown,
    answer: &ConsentAnswer,
    carried: &[Decision],
    signed_at: i64,
    nonce_bytes: [u8; 16],
) -> Result<Built, String> {
    if addon.manifest_sha256 != shown.manifest_sha256 || addon.version != shown.version {
        return Err(CHANGED.to_owned());
    }
    let manifest_sha256 = hash(&addon.manifest_sha256)?;
    let replaces = addon.last_nonce.as_deref().map(nonce).transpose()?;
    for s in &shown.requests {
        if !addon
            .permissions
            .iter()
            .any(|r| r.request_sha256 == s.request_sha256)
        {
            return Err(CHANGED.to_owned());
        }
    }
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
    let mut decisions = Vec::new();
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
        let described: PermissionRequest = serde_json::from_value(r.request.clone())
            .map_err(|e| format!("the Node sent a request this app can't read: {e}"))?;
        if described.permission() != permission
            || hash(&r.request_sha256)?
                != dn_plugin_api::permission_request_sha256(addon.api_major, &described)
        {
            return Err(format!(
                "the Node's description of its {} request doesn't match its hash, so nothing was signed",
                r.permission
            ));
        }
        let name = dotted(permission);
        let shown_here = shown
            .requests
            .iter()
            .find(|s| s.request_sha256 == r.request_sha256);
        let (allowed, scope) = if let Some(s) = shown_here {
            if s.permission != name {
                return Err(CHANGED.to_owned());
            }
            if let Some(kept) = &s.kept_scope {
                // What was shown as in force must still be what the Node holds.
                let same = addon
                    .allowed
                    .iter()
                    .any(|x| x.request_sha256 == r.request_sha256 && x.scope == *kept);
                if !same {
                    return Err(CHANGED.to_owned());
                }
                let scope = parse_scope_for(permission, kept).map_err(|e| e.to_string())?;
                if answer.allowed.iter().any(|a| a == name) {
                    (true, scope)
                } else {
                    (false, unallowed_scope(permission)?)
                }
            } else if answer.allowed.iter().any(|a| a == name) {
                (true, chosen_scope(permission, answer)?)
            } else {
                (false, unallowed_scope(permission)?)
            }
        } else if let Some(d) = carried
            .iter()
            .find(|d| d.request_sha256 == r.request_sha256)
        {
            let scope = parse_scope_for(permission, &d.scope).map_err(|e| e.to_string())?;
            // Only what this computer signed, and never a cloud model from a record.
            if matches!(scope, SignedScope::Models { cloud: true }) {
                (false, unallowed_scope(permission)?)
            } else {
                (d.allowed, scope)
            }
        } else {
            (false, unallowed_scope(permission)?)
        };
        decisions.push(Decision {
            request_sha256: r.request_sha256.clone(),
            allowed,
            scope: serde_json::to_value(&scope).map_err(|e| e.to_string())?,
        });
        body.permissions.push((
            permission,
            SignedPermission {
                request_sha256: hash(&r.request_sha256)?,
                allowed,
                scope,
            },
        ));
    }
    // The services the person ticked: each must be a row the dialog listed, and is signed
    // through the request shown with it, which must also be shown, still the Node's, and
    // allowed now. Never a cloud choice from here. A ticked service whose request isn't
    // allowed is left out: the Node would drop it anyway.
    let requests: Vec<(&str, PermissionRequest)> = addon
        .permissions
        .iter()
        .filter_map(|r| {
            let req: PermissionRequest = serde_json::from_value(r.request.clone()).ok()?;
            Some((r.request_sha256.as_str(), req))
        })
        .filter(|(h, _)| {
            shown.requests.iter().any(|s| s.request_sha256 == *h)
                && decisions
                    .iter()
                    .any(|d| d.request_sha256 == *h && d.allowed)
        })
        .collect();
    for chosen in &answer.origins {
        let row = shown
            .origins
            .iter()
            .find(|o| &o.origin == chosen)
            .ok_or_else(|| CHANGED.to_owned())?;
        let server = chosen
            .strip_prefix("mcp:")
            .ok_or_else(|| CHANGED.to_owned())?;
        let shown_by = row
            .request_sha256
            .as_deref()
            .ok_or_else(|| CHANGED.to_owned())?;
        let Some(by) = requested_by(&requests, server) else {
            continue;
        };
        if by != shown_by {
            return Err(CHANGED.to_owned());
        }
        let origin = dn_core::origin::OriginId::mcp(server)
            .map_err(|e| format!("a service name this app can't read: {e}"))?;
        if body.origins.iter().any(|o| o.origin == origin) {
            continue;
        }
        body.origins.push(dn_addon_consent::load::SignedOrigin {
            origin,
            request_sha256: hash(by)?,
            cloud: false,
        });
    }
    let (message, signature) = body.sign(keys)?;
    Ok(Built {
        message,
        signature,
        decisions,
    })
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

// What the desktop's commands call: they ask the paired Node now.

/// The add-ons the paired Node reports (the "On ‹Node›" card), asked now. Nothing is
/// remembered: a Node that can't be reached shows no list.
pub async fn list(state: &Arc<AppState>) -> IpcResult<NodeAddons> {
    let (_, link, mut ch) = crate::node::member_channel(state).await?;
    let answer = dn_sync_engine::node_wire::request_addon_list(&mut ch).await;
    let l = match answer {
        Ok(l) => l,
        Err(e) => {
            let _ = ch.close().await;
            return Err(crate::node::channel_problem(&link, &e));
        }
    };
    // The Node's connected services, for the rows that let an add-on read what they return,
    // asked on the same channel. If they can't be read, what add-ons read already is still
    // listed (saving the dialog doesn't drop it unseen), the error is logged and the card says so.
    let listed = dn_sync_engine::node_wire::request_connect_servers(&mut ch).await;
    let _ = ch.close().await;
    let names = state.connect_catalogue().ok();
    let mut unavailable = None;
    let ids: Vec<String> = match listed {
        Ok(list) => list.into_iter().map(|s| s.server).collect(),
        Err(e) => {
            eprintln!("almend: couldn't read {}'s Connect services: {e}", l.node);
            unavailable = Some(format!(
                "Couldn't read {}'s services; only the ones in use are listed.",
                l.node
            ));
            l.addons
                .iter()
                .flat_map(|a| a.origins.iter())
                .filter_map(|o| o.strip_prefix("mcp:").map(str::to_owned))
                .collect()
        }
    };
    let servers: Vec<(String, String)> = ids
        .into_iter()
        .map(|id| {
            let service = names
                .as_ref()
                .and_then(|c| c.entries.iter().find(|e| e.id == id))
                .map_or_else(|| id.clone(), |e| e.service.clone());
            (id, service)
        })
        .collect();
    let mut view = view(&l.node, l.jobs_paused, &l.addons, &servers);
    view.services_unavailable = unavailable;
    Ok(view)
}

/// Pauses or resumes every background job on the Node: signed here, sent once, never queued
/// (ADR-0014 §6a). `Ok` is the state the Node now holds, which the switch shows; an answer
/// that doesn't come is `node_unconfirmed` and the switch stays where the Node last said.
pub async fn set_paused_now(state: &Arc<AppState>, paused: bool) -> IpcResult<bool> {
    /// How long to wait for the Node's answer once the message has left.
    const ANSWER_SECS: u64 = 30;
    set_paused(state, paused, ANSWER_SECS).await
}

/// Whether the paired Node holds its jobs paused now, as it reports; `None` when it can't be
/// asked in `answer_secs`. Stop everything (#1252) reads it before pausing, so that **Resume
/// jobs** never lifts a pause the person set.
pub async fn jobs_paused(state: &Arc<AppState>, answer_secs: u64) -> Option<bool> {
    let (_, _, mut ch) = crate::node::member_channel(state).await.ok()?;
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(answer_secs),
        dn_sync_engine::node_wire::request_addon_list(&mut ch),
    )
    .await;
    let _ = ch.close().await;
    answer.ok()?.ok().map(|l| l.jobs_paused)
}

/// [`set_paused_now`], waiting `answer_secs` for the Node's answer; Stop everything
/// (#1252) waits less than the add-ons screen does.
pub async fn set_paused(state: &Arc<AppState>, paused: bool, answer_secs: u64) -> IpcResult<bool> {
    use dn_sync_engine::node_wire;
    let (keys, link, mut ch) = crate::node::member_channel(state).await?;
    let result = async {
        let nonce = dn_sync_engine::change::GroupId::random()
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .0;
        let (message, signature) =
            dn_sync_engine::pause::sign_pause(&keys, link.node.id, paused, dn_store::now_ms(), nonce)
                .map_err(|e| IpcError::new("node", e))?;
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(answer_secs),
            node_wire::send_set_paused(&mut ch, &message, &signature),
        )
        .await;
        match sent {
            Ok(Ok(Ok(applied))) => Ok(applied.paused),
            Ok(Ok(Err((reason, _)))) if reason == node_wire::UNAVAILABLE => Err(IpcError::new(
                "node_unavailable",
                "The Node couldn't check it just now. Nothing changed. Try again.",
            )),
            Ok(Ok(Err((reason, detail)))) => Err(IpcError::new(
                "node_refused",
                detail.unwrap_or_else(|| format!("refused ({reason})")),
            )),
            Ok(Err(dn_sync::SyncError::Refused(reason))) => {
                Err(IpcError::new("node_refused", reason))
            }
            Ok(Err(e @ dn_sync::SyncError::NodeTooOld { .. })) => {
                Err(crate::node::channel_problem(&link, &e))
            }
            Ok(Err(_)) | Err(_) => Err(IpcError::new(
                "node_unconfirmed",
                "The Node hasn't confirmed. It applies the change only if it arrives within 10 minutes.",
            )),
        }
    }
    .await;
    let _ = ch.close().await;
    result
}

/// The person's choice for a Node's add-on: signed here with this computer's key and sent
/// once to the Node, which checks it and answers. What is signed is what the dialog
/// showed (`shown`), never what the Node lists afterwards: an add-on that changed meanwhile
/// is `node_changed`. `node_refused` carries the Node's reason; `node_unavailable` says the
/// Node couldn't check it now; `node_unconfirmed` says the message left and no answer came,
/// so it may still apply.
pub async fn consent(
    state: &Arc<AppState>,
    id: String,
    shown: Shown,
    answer: ConsentAnswer,
) -> IpcResult<()> {
    use dn_sync_engine::node_wire::{self, ConsentAnswer as NodeAnswer};
    /// How long to wait for the Node's answer once the message has left.
    const ANSWER_SECS: u64 = 30;
    let (keys, link, mut ch) = crate::node::member_channel(state).await?;
    let result = async {
        // The Node's own list now: the same add-on as shown, and its last nonce.
        let (node_name, _, addons) = node_wire::request_addons(&mut ch)
            .await
            .map_err(|e| crate::node::channel_problem(&link, &e))?;
        let addon = addons.iter().find(|a| a.id == id).ok_or_else(|| {
            IpcError::new("node_refused", "The Node doesn't have that add-on any more.")
        })?;
        let db_err = |e: rusqlite::Error| IpcError::new("node", e.to_string());
        // What this computer signed before, if it is what the Node has in force.
        let carried = match &addon.last_nonce {
            Some(n) => recorded(&*state.db()?, &id, n)
                .map_err(db_err)?
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let nonce = dn_sync_engine::change::GroupId::random()
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .0;
        let signed_at = dn_store::now_ms();
        let built = build_consent(
            link.node.id,
            &keys,
            addon,
            &shown,
            &answer,
            &carried,
            signed_at,
            nonce,
        )
        .map_err(|e| {
            if e == CHANGED {
                IpcError::new("node_changed", e)
            } else {
                IpcError::new("node", e)
            }
        })?;
        // Kept before it is sent, so a consent that applies late still carries over.
        record(
            &*state.db()?,
            &id,
            &dn_addon_consent::signed_consent::hex(&nonce),
            &built.decisions,
            signed_at,
        )
        .map_err(db_err)?;
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(ANSWER_SECS),
            node_wire::send_addon_consent(&mut ch, &built.message, &built.signature),
        )
        .await;
        match sent {
            Ok(Ok(NodeAnswer::Applied(_))) => Ok(()),
            Ok(Ok(NodeAnswer::Refused { reason, .. })) if reason == node_wire::UNAVAILABLE => {
                Err(IpcError::new(
                    "node_unavailable",
                    "The Node couldn't check it just now. Nothing changed. Try again.",
                ))
            }
            Ok(Ok(NodeAnswer::Refused { reason, detail })) => Err(IpcError::new(
                "node_refused",
                detail.unwrap_or_else(|| format!("refused ({reason})")),
            )),
            Ok(Err(dn_sync::SyncError::Refused(reason))) => {
                Err(IpcError::new("node_refused", reason))
            }
            // The message may have left: no answer isn't a no.
            Ok(Err(_)) | Err(_) => Err(IpcError::new(
                "node_unconfirmed",
                format!(
                    "{node_name} hasn't confirmed. It applies the change only if it arrives within 10 minutes."
                ),
            )),
        }
    }
    .await;
    let _ = ch.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_addon_consent::signed_consent::test_util::diary;
    use dn_addon_consent::signed_consent::{VerifyCtx, hex, verify_consent};
    use dn_plugin_api::{manifest_sha256, permission_request_sha256};
    use dn_store::MigrationSet;
    use dn_sync::devices::{DeviceKind, DeviceList};
    use dn_sync::transport::{NodeAllowed, NodeConsent, NodeRequest};

    /// `diary` as a Node lists it: no consent in force.
    fn listed() -> NodeAddon {
        let m = diary();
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
            MigrationSet::new("app_node_consents", migrations()),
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

    /// What the dialog showed for `names` of `a`'s requests.
    fn shown(a: &NodeAddon, names: &[&str]) -> Shown {
        shown_with(a, names, &["google-gmail"])
    }

    fn shown_with(a: &NodeAddon, names: &[&str], servers: &[&str]) -> Shown {
        let reqs: Vec<(&str, PermissionRequest)> = a
            .permissions
            .iter()
            .filter_map(|r| {
                Some((
                    r.request_sha256.as_str(),
                    serde_json::from_value(r.request.clone()).ok()?,
                ))
            })
            .collect();
        Shown {
            origins: servers
                .iter()
                .map(|s| ShownOrigin {
                    origin: format!("mcp:{s}"),
                    request_sha256: requested_by(&reqs, s).map(str::to_owned),
                })
                .collect(),
            manifest_sha256: a.manifest_sha256.clone(),
            version: a.version.clone(),
            requests: a
                .permissions
                .iter()
                .filter_map(|r| {
                    let req: PermissionRequest = serde_json::from_value(r.request.clone()).unwrap();
                    let name = dotted(req.permission());
                    names.contains(&name).then(|| ShownRequest {
                        permission: name.to_owned(),
                        request_sha256: r.request_sha256.clone(),
                        kept_scope: None,
                    })
                })
                .collect(),
        }
    }

    fn build(
        w: &World,
        a: &NodeAddon,
        sh: &Shown,
        ans: &ConsentAnswer,
        carried: &[Decision],
    ) -> Result<Built, String> {
        build_consent(
            w.node.id(),
            &w.laptop,
            a,
            sh,
            ans,
            carried,
            NOW - 1_000,
            NONCE,
        )
    }

    fn verify(w: &World, b: &Built) -> dn_addon_consent::signed_consent::Verified {
        let m = [diary()];
        let ctx = VerifyCtx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
            addons: &m,
        };
        verify_consent(&b.message, &b.signature, &ctx).expect("the Node accepts it")
    }

    /// What is signed here is what the Node's own check accepts, and grants exactly what the
    /// person chose: nothing for what wasn't shown or wasn't ticked.
    #[test]
    fn what_is_signed_here_passes_the_nodes_check_and_grants_only_what_was_chosen() {
        let w = world();
        let a = listed();
        let b = build(
            &w,
            &a,
            &shown(&a, &["memory", "network", "chats.read"]),
            &answer(&["memory", "chats.read"]),
            &[],
        )
        .unwrap();
        let allowed: Vec<_> = verify(&w, &b)
            .grants
            .permissions
            .iter()
            .map(|p| p.allowed)
            .collect();
        // diary asks: memory, network, tools_call, chats_read.
        assert_eq!(allowed, [true, false, false, true]);
    }

    fn with_origins(origins: &[&str]) -> ConsentAnswer {
        ConsentAnswer {
            origins: origins.iter().map(|s| (*s).to_owned()).collect(),
            ..answer(&["tools.call"])
        }
    }

    /// The dialog lists each of the Node's services the add-on's tools reach, ticked when it
    /// reads it already, and no other.
    #[test]
    fn the_dialog_offers_the_nodes_services_its_tools_reach() {
        let mut a = listed();
        let servers = vec![
            ("google-gmail".to_owned(), "Gmail".to_owned()),
            ("linear".to_owned(), "Linear".to_owned()),
        ];
        let rows = view("Home", false, std::slice::from_ref(&a), &servers).addons[0]
            .consent
            .origins
            .clone();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].origin.as_str(),
                rows[0].service.as_str(),
                rows[0].granted
            ),
            ("mcp:google-gmail", "Gmail", false)
        );
        a.origins = vec!["mcp:google-gmail".into()];
        let rows = view("Home", false, &[a], &servers).addons[0]
            .consent
            .origins
            .clone();
        assert!(rows[0].granted);
    }

    /// A ticked service is signed through the request that reaches its tools, and the Node's
    /// own check accepts it; unticked, nothing is signed; a service no request reaches is
    /// never signed.
    #[test]
    fn a_ticked_service_is_signed_through_its_request_and_nothing_else_is() {
        let w = world();
        let a = listed();
        let sh = shown(&a, &["tools.call"]);
        let b = build(&w, &a, &sh, &with_origins(&["mcp:google-gmail"]), &[]).unwrap();
        let v = verify(&w, &b);
        let got: Vec<_> = v
            .grants
            .origins
            .iter()
            .map(|o| (o.origin.as_str().to_owned(), o.cloud))
            .collect();
        assert_eq!(got, [("mcp:google-gmail".to_owned(), false)]);
        let none = build(&w, &a, &sh, &with_origins(&[]), &[]).unwrap();
        assert!(verify(&w, &none).grants.origins.is_empty());
        assert_eq!(
            build(&w, &a, &sh, &with_origins(&["mcp:linear"]), &[]).unwrap_err(),
            CHANGED
        );
        assert_eq!(
            build(&w, &a, &sh, &with_origins(&["google-gmail"]), &[]).unwrap_err(),
            CHANGED
        );
    }

    /// Only a service the dialog listed is signed, whatever a wide pattern reaches; and a
    /// grant in force is always listed, so it is never dropped unseen.
    #[test]
    fn an_unlisted_service_is_never_signed_and_a_grant_in_force_is_always_shown() {
        let w = world();
        let a = listed();
        // Listed in the answer, but not a row the dialog showed.
        let sh = shown_with(&a, &["tools.call"], &[]);
        assert_eq!(
            build(&w, &a, &sh, &with_origins(&["mcp:google-gmail"]), &[]).unwrap_err(),
            CHANGED
        );
        // The request isn't allowed now: nothing is signed for it.
        let sh = shown(&a, &["tools.call"]);
        let off = ConsentAnswer {
            origins: vec!["mcp:google-gmail".into()],
            ..answer(&[])
        };
        assert!(
            verify(&w, &build(&w, &a, &sh, &off, &[]).unwrap())
                .grants
                .origins
                .is_empty()
        );
        // In force: one the Node removed, and one nothing reaches. Both are rows.
        let mut held = listed();
        held.origins = vec!["mcp:google-gmail".into(), "mcp:old".into()];
        let rows = view("Home", false, &[held], &[]).addons[0]
            .consent
            .origins
            .clone();
        let by = |o: &str| rows.iter().find(|r| r.origin == o).unwrap().clone();
        assert!(by("mcp:google-gmail").granted && by("mcp:google-gmail").keepable);
        assert_eq!(
            by("mcp:google-gmail").note.as_deref(),
            Some("Removed from Home.")
        );
        assert!(by("mcp:old").granted && !by("mcp:old").keepable);
        assert!(by("mcp:old").note.is_some());
    }

    /// A server whose id contains a dot isn't reached by its parent's pattern.
    #[test]
    fn a_dotted_server_id_isnt_reached_by_its_parents_tools() {
        use dn_addons::views::pattern_reaches as r;
        assert!(r("mcp.a.send", "a"));
        assert!(!r("mcp.a.b.send", "a"));
        assert!(r("mcp.a.b.send", "a.b"));
        assert!(r("mcp.a.*", "a"));
        assert!(r("mcp.*", "a"));
        assert!(!r("mcp.b.*", "a"));
    }

    /// A Node that changes a request between showing it and the click (a host swapped, a
    /// different manifest, a request gone) gets nothing signed.
    #[test]
    fn a_node_that_changes_its_list_between_the_two_calls_gets_nothing_signed() {
        let w = world();
        let a = listed();
        let sh = shown(&a, &["network"]);
        // The host is swapped: the request is now another one, with its own hash.
        let mut swapped = a.clone();
        let net = &mut swapped.permissions[1];
        net.request = serde_json::to_value(PermissionRequest::Network {
            hosts: vec!["evil.example".into()],
        })
        .unwrap();
        net.request_sha256 = hex(&permission_request_sha256(
            swapped.api_major,
            &serde_json::from_value(net.request.clone()).unwrap(),
        ));
        let e = build(&w, &swapped, &sh, &answer(&["network"]), &[]).unwrap_err();
        assert_eq!(e, CHANGED);
        // Another version or manifest.
        let mut newer = a.clone();
        newer.version = "1.3.0".into();
        assert_eq!(
            build(&w, &newer, &sh, &answer(&["network"]), &[]).unwrap_err(),
            CHANGED
        );
        let mut other = a.clone();
        other.manifest_sha256 = hex(&[5; 32]);
        assert_eq!(
            build(&w, &other, &sh, &answer(&["network"]), &[]).unwrap_err(),
            CHANGED
        );
        // A request the person was shown is gone.
        let mut fewer = a.clone();
        fewer.permissions.remove(1);
        assert_eq!(
            build(&w, &fewer, &sh, &answer(&["network"]), &[]).unwrap_err(),
            CHANGED
        );
        // And a name that doesn't go with the hash it was shown under.
        let mut renamed = sh.clone();
        renamed.requests[0].permission = "memory".into();
        assert_eq!(
            build(&w, &a, &renamed, &answer(&["memory"]), &[]).unwrap_err(),
            CHANGED
        );
    }

    /// What the Node says is in force is never signed. Only what this computer signed
    /// before is carried over, and only when the Node's last nonce is that consent's.
    #[test]
    fn only_what_this_computer_signed_is_carried_over_and_never_a_cloud_model() {
        let w = world();
        let mut a = listed();
        // The Node claims memory and chats are allowed, with whatever scope it likes.
        a.allowed = vec![
            NodeAllowed {
                request_sha256: a.permissions[0].request_sha256.clone(),
                scope: serde_json::json!({"kind": "none"}),
            },
            NodeAllowed {
                request_sha256: a.permissions[3].request_sha256.clone(),
                scope: serde_json::json!({"kind": "chats", "scope": "all"}),
            },
        ];
        a.last_nonce = Some(hex(&[9; 16]));
        let sh = shown(&a, &["network"]);
        // This computer has no record of that consent: nothing is carried over.
        let b = build(&w, &a, &sh, &answer(&["network"]), &[]).unwrap();
        let allowed: Vec<_> = verify(&w, &b)
            .grants
            .permissions
            .iter()
            .map(|p| p.allowed)
            .collect();
        assert_eq!(
            allowed,
            [false, true, false, false],
            "memory and chats dropped, not signed"
        );
        // With a record of its own, memory is carried over; chats were never in it.
        let kept = [Decision {
            request_sha256: a.permissions[0].request_sha256.clone(),
            allowed: true,
            scope: serde_json::json!({"kind": "none"}),
        }];
        let b = build(&w, &a, &sh, &answer(&["network"]), &kept).unwrap();
        let allowed: Vec<_> = verify(&w, &b)
            .grants
            .permissions
            .iter()
            .map(|p| p.allowed)
            .collect();
        assert_eq!(allowed, [true, true, false, false]);
        // `replaces` is the nonce the Node showed.
        assert!(
            String::from_utf8(b.message)
                .unwrap()
                .contains(&hex(&[9; 16]))
        );
        // A record that says "cloud" is never signed as allowed.
        let m = {
            let mut m = diary();
            m.permissions.push(PermissionRequest::Models);
            m
        };
        let mut a = listed();
        let req = PermissionRequest::Models;
        a.permissions.push(NodeRequest {
            permission: "models".into(),
            request_sha256: hex(&permission_request_sha256(m.api_major, &req)),
            request: serde_json::to_value(&req).unwrap(),
        });
        a.manifest_sha256 = hex(&manifest_sha256(&m));
        let cloud = [Decision {
            request_sha256: a.permissions[4].request_sha256.clone(),
            allowed: true,
            scope: serde_json::json!({"kind": "models", "cloud": true}),
        }];
        let sh = shown(&a, &["network"]);
        let b = build(&w, &a, &sh, &answer(&["network"]), &cloud).unwrap();
        let text = String::from_utf8(b.message).unwrap();
        assert!(!text.contains("\"cloud\":true"), "{text}");
    }

    #[test]
    fn nothing_is_signed_from_a_hash_or_nonce_the_node_got_wrong() {
        let w = world();
        let a = listed();
        let sh = shown(&a, &[]);
        let mut bad = a.clone();
        bad.manifest_sha256 = "zz".into();
        let sh_bad = Shown {
            manifest_sha256: "zz".into(),
            ..sh.clone()
        };
        assert!(build(&w, &bad, &sh_bad, &answer(&[]), &[]).is_err());
        let mut bad = a.clone();
        bad.permissions[0].request_sha256 = "12".into();
        assert!(build(&w, &bad, &sh, &answer(&[]), &[]).is_err());
        // A request that isn't the one its hash says.
        let mut bad = a.clone();
        bad.permissions[0].request_sha256 = bad.permissions[1].request_sha256.clone();
        let e = build(&w, &bad, &sh, &answer(&[]), &[]).unwrap_err();
        assert!(e.contains("doesn't match its hash"), "{e}");
        // A nonce is exactly 32 hex characters: no padding, no other length.
        let mut bad = a.clone();
        bad.last_nonce = Some("0102".into());
        assert!(build(&w, &bad, &sh, &answer(&[]), &[]).is_err());
        bad.last_nonce = Some(format!("{}00", hex(&[1; 16])));
        assert!(build(&w, &bad, &sh, &answer(&[]), &[]).is_err());
    }

    #[test]
    fn what_this_computer_signed_is_kept_by_nonce_and_only_the_latest_few() {
        let w = world();
        let d = |h: &str| Decision {
            request_sha256: h.into(),
            allowed: true,
            scope: serde_json::json!({"kind": "none"}),
        };
        for n in 0..6u8 {
            record(
                &w.conn,
                "diary",
                &hex(&[n; 16]),
                &[d("aa")],
                100 + i64::from(n),
            )
            .unwrap();
        }
        assert!(
            recorded(&w.conn, "diary", &hex(&[5; 16]))
                .unwrap()
                .is_some()
        );
        assert!(
            recorded(&w.conn, "diary", &hex(&[0; 16]))
                .unwrap()
                .is_none(),
            "older ones go"
        );
        assert!(
            recorded(&w.conn, "other", &hex(&[5; 16]))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_list_shows_what_to_ask_and_who_allowed_it() {
        let mut a = listed();
        let v = view("Home server", false, std::slice::from_ref(&a), &[]);
        let row = &v.addons[0];
        assert!(row.needs_consent && row.consent.first);
        assert_eq!(row.state, "off");
        assert_eq!(row.consent.permissions.len(), 4);
        assert_eq!(row.shown.requests.len(), 4);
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
        let row = &view("Home server", false, &[a.clone()], &[]).addons[0].clone();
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
        assert_eq!(
            row.shown.requests[0].request_sha256,
            a.permissions[1].request_sha256
        );
    }

    /// What is in force from another computer is shown, ticked, and signed again only if it
    /// is left ticked, with the scope that was shown (a cloud model only if shown as such).
    #[test]
    fn what_another_computer_allowed_is_shown_and_signed_only_if_left_ticked() {
        let w = world();
        let m = {
            let mut m = diary();
            m.permissions.push(PermissionRequest::Models);
            m
        };
        let mut a = listed();
        let req = PermissionRequest::Models;
        a.permissions.push(NodeRequest {
            permission: "models".into(),
            request_sha256: hex(&permission_request_sha256(m.api_major, &req)),
            request: serde_json::to_value(&req).unwrap(),
        });
        a.manifest_sha256 = hex(&manifest_sha256(&m));
        a.enabled = true;
        a.consent = Some(NodeConsent {
            signer: "ab".into(),
            signer_name: Some("Office laptop".into()),
            signed_at: 1_796_000_000_000,
            version: "1.0.0".into(),
            manifest_sha256: a.manifest_sha256.clone(),
            nonce: hex(&[1; 16]),
            holds: true,
        });
        let cloud = serde_json::json!({"kind": "models", "cloud": true});
        a.allowed = vec![NodeAllowed {
            request_sha256: a.permissions[4].request_sha256.clone(),
            scope: cloud.clone(),
        }];
        a.needs_consent = vec![a.permissions[1].request_sha256.clone()];
        let row = view("Node", false, std::slice::from_ref(&a), &[])
            .addons
            .remove(0);
        assert_eq!(row.kept.len(), 1);
        assert_eq!(row.kept[0].from, "Office laptop");
        assert_eq!(row.kept[0].scope, "Including cloud models");
        // Left ticked: signed as shown.
        let b = build(&w, &a, &row.shown, &answer(&["network", "models"]), &[]).unwrap();
        assert!(
            String::from_utf8(b.message)
                .unwrap()
                .contains("\"cloud\":true")
        );
        // Unticked: not allowed.
        let b = build(&w, &a, &row.shown, &answer(&["network"]), &[]).unwrap();
        assert!(
            !String::from_utf8(b.message)
                .unwrap()
                .contains("\"cloud\":true")
        );
        // The Node's scope changed after it was shown: nothing is signed.
        let mut changed = a.clone();
        changed.allowed[0].scope = serde_json::json!({"kind": "models", "cloud": false});
        assert_eq!(
            build(&w, &changed, &row.shown, &answer(&["models"]), &[]).unwrap_err(),
            CHANGED
        );
    }
}

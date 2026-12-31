// SPDX-License-Identifier: Elastic-2.0
//! The add-on messages on the paired channel (ADR-0014 §6a, protocol minor 2): the list of
//! the Node's add-ons a paired device asks for, and a consent signed on a paired desktop,
//! checked, stored and put in force on the running add-on in one step. The connection loop
//! has already checked that the sender is a current member.

use super::{AddonEntry, Shared, lock};
use dn_addon_consent::consent::{ConsentRefusal, StoredConsent};
use dn_addon_consent::load::SignedGrants;
use dn_addon_consent::signed_consent::{self as consent, Refusal, VerifyCtx, hex};
use dn_store::Connection;
use dn_sync::devices::DeviceList;
use dn_sync::identity::DeviceId;
use dn_sync::transport::{
    Message, NodeAddon, NodeAllowed, NodeConsent, NodeRequest, PROTOCOL_MINOR,
};
use dn_sync_engine::node_wire;
use dn_sync_engine::signed::signer_holds;

/// `AddonsRequest`: each add-on of the build, as its consent in force says.
pub(super) fn list(shared: &Shared) -> Message {
    let conn = lock(&shared.db);
    let addons: Result<Vec<_>, String> = shared
        .addon_grants
        .iter()
        .map(|a| listed(&conn, shared.keys.id(), a))
        .collect();
    match addons {
        Ok(addons) => {
            let state = match dn_sync_engine::pause::state(&conn) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("dn node: reading the pause state failed: {e}");
                    return Message::Refused {
                        reason: "The Node couldn't read its add-ons. Try again.".into(),
                    };
                }
            };
            // The scheduler's own flag is the truth (the Node's own `dn` may set it too);
            // who and when only say how the last message set it.
            let paused = dn_jobs::store::paused(&conn).unwrap_or(false);
            let by = state.filter(|s| s.paused && paused);
            Message::Addons {
                node: shared.base.name.clone(),
                protocol_minor: PROTOCOL_MINOR,
                addons,
                jobs_paused: paused,
                paused_by: by.as_ref().map(|s| s.signer.clone()),
                paused_at: by.map(|s| s.signed_at),
            }
        }
        Err(e) => {
            eprintln!("dn node: listing the add-ons failed: {e}");
            Message::Refused {
                reason: "The Node couldn't read its add-ons. Try again.".into(),
            }
        }
    }
}

/// One add-on as listed: its stored consent checked again as at load (a row that fails
/// grants nothing, and shows `holds: false`).
fn listed(conn: &Connection, node: DeviceId, a: &AddonEntry) -> Result<NodeAddon, String> {
    let id = &a.manifest.id;
    let last_nonce = dn_addon_consent::consent::last_nonce(conn, id).map_err(|e| e.to_string())?;
    let Some(row) =
        dn_addon_consent::consent::signed_consent(conn, id).map_err(|e| e.to_string())?
    else {
        return describe(a, None, last_nonce);
    };
    let ctx = VerifyCtx {
        node,
        devices: conn,
        now_ms: dn_store::now_ms(),
        addons: &[],
    };
    let grants = match consent::verify_stored(&row, &ctx) {
        Ok(g) => Some(g),
        Err(Refusal::Unavailable(e)) => return Err(e),
        Err(_) => None,
    };
    let signer_name = signer_name(conn, &row.signer)?;
    describe(
        a,
        Some(InForce {
            row: &row,
            signer_name,
            grants: grants.as_ref(),
        }),
        last_nonce,
    )
}

fn signer_name(conn: &Connection, signer: &str) -> Result<Option<String>, String> {
    let Some(id) = DeviceId::from_hex(signer) else {
        return Ok(None);
    };
    Ok(DeviceList::get(conn, id)
        .map_err(|e| e.to_string())?
        .map(|d| d.name))
}

/// The consent in force, with what it grants if it holds (`None`: it doesn't).
struct InForce<'a> {
    row: &'a StoredConsent,
    signer_name: Option<String>,
    grants: Option<&'a SignedGrants>,
}

/// What a paired device is shown of `a`, from its consent in force (if any). Reads nothing.
fn describe(
    a: &AddonEntry,
    in_force: Option<InForce<'_>>,
    last_nonce: Option<[u8; 16]>,
) -> Result<NodeAddon, String> {
    let m = &a.manifest;
    let json = |e: serde_json::Error| e.to_string();
    let requests: Vec<([u8; 32], &dn_plugin_api::PermissionRequest)> = m
        .permissions
        .iter()
        .map(|r| (dn_plugin_api::permission_request_sha256(m.api_major, r), r))
        .collect();
    let mut permissions = Vec::new();
    for (h, r) in &requests {
        let permission = match serde_json::to_value(r.permission()).map_err(json)? {
            serde_json::Value::String(p) => p,
            other => return Err(format!("a permission written as {other}")),
        };
        permissions.push(NodeRequest {
            permission,
            request_sha256: hex(h),
            request: serde_json::to_value(r).map_err(json)?,
        });
    }
    let signed = in_force.as_ref().and_then(|f| f.grants);
    let (_, origins, _) = dn_addon_consent::load::from_signed(m, signed);
    let enabled = signed.is_some_and(|s| s.enabled);
    let mut allowed = Vec::new();
    for p in signed
        .iter()
        .filter(|s| s.enabled)
        .flat_map(|s| &s.permissions)
    {
        if p.allowed && requests.iter().any(|(h, _)| *h == p.request_sha256) {
            allowed.push(NodeAllowed {
                request_sha256: hex(&p.request_sha256),
                scope: serde_json::to_value(&p.scope).map_err(json)?,
            });
        }
    }
    let needs_consent = requests
        .iter()
        .filter(|(h, _)| {
            !signed.is_some_and(|s| s.permissions.iter().any(|p| p.request_sha256 == *h))
        })
        .map(|(h, _)| hex(h))
        .collect();
    Ok(NodeAddon {
        id: m.id.to_string(),
        name: m.name.clone(),
        version: m.version.clone(),
        api_major: m.api_major,
        manifest_sha256: hex(&dn_plugin_api::manifest_sha256(m)),
        permissions,
        enabled,
        allowed,
        origins: origins
            .iter()
            .map(|o| o.origin.as_str().to_owned())
            .collect(),
        consent: in_force.map(|f| NodeConsent {
            signer: f.row.signer.clone(),
            signer_name: f.signer_name,
            signed_at: f.row.signed_at,
            version: f.row.version.clone(),
            manifest_sha256: hex(&f.row.manifest_sha256),
            nonce: hex(&f.row.nonce),
            holds: f.grants.is_some(),
        }),
        last_nonce: last_nonce.map(|n| hex(&n)),
        needs_consent,
        not_running: a.not_running.clone(),
    })
}

/// A refused consent: its code, the sentence sent with it (none for `unavailable`), and
/// what the Node's log says.
struct Refused {
    code: &'static str,
    detail: Option<String>,
    log: String,
}

impl Refused {
    fn unavailable(cause: String) -> Self {
        Self {
            code: node_wire::UNAVAILABLE,
            detail: None,
            log: cause,
        }
    }
}

impl From<Refusal> for Refused {
    fn from(r: Refusal) -> Self {
        Self {
            code: r.code(),
            detail: r.wire_detail(),
            log: r.to_string(),
        }
    }
}

impl From<ConsentRefusal> for Refused {
    fn from(r: ConsentRefusal) -> Self {
        match r.code() {
            Some(code) => Self {
                code,
                detail: Some(r.to_string()),
                log: r.to_string(),
            },
            // A database failure has no code of its own.
            None => Self::unavailable(r.to_string()),
        }
    }
}

/// `AddonConsent` from `from`: checked (steps 1 to 6), stored (steps 7 and 8, membership
/// checked again in the same transaction), and the running add-on's grants replaced, all
/// while the database is held, so a removal can't come between them. Refused, nothing
/// changes.
pub(super) fn apply(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    match checked_and_applied(shared, message, signature) {
        Ok(addon) => {
            eprintln!(
                "dn node: {} ({}) put a new consent in force for add-on {}",
                from.name, from.id, addon.name
            );
            Message::AddonConsentApplied {
                addon: Box::new(addon),
            }
        }
        Err(r) => {
            eprintln!(
                "dn node: an add-on consent from {} ({}) was refused ({}): {}",
                from.name, from.id, r.code, r.log
            );
            Message::AddonConsentRefused {
                reason: r.code.to_owned(),
                detail: r.detail,
            }
        }
    }
}

fn checked_and_applied(
    shared: &Shared,
    message: &str,
    signature: &str,
) -> Result<NodeAddon, Refused> {
    let (Some(message), Some(signature)) = (
        dn_sync::b64::decode(message),
        dn_sync::b64::decode(signature),
    ) else {
        return Err(
            Refusal::Malformed("the message or the signature isn't base64url".into()).into(),
        );
    };
    // Too big is refused before the database is locked: step 1 needs no database, and a
    // member with no valid signature mustn't be able to hold the lock while it parses.
    if message.len() > consent::MAX_MESSAGE {
        return Err(Refusal::Malformed(format!(
            "it's {} bytes; the most is {}",
            message.len(),
            consent::MAX_MESSAGE
        ))
        .into());
    }
    // Only a running add-on takes a consent: one that didn't load is `unknown_addon`.
    let running: Vec<_> = shared
        .addon_grants
        .iter()
        .filter(|a| a.running)
        .map(|a| a.manifest.clone())
        .collect();
    let now_ms = dn_store::now_ms();
    let conn = lock(&shared.db);
    let ctx = VerifyCtx {
        node: shared.keys.id(),
        devices: &conn,
        now_ms,
        addons: &running,
    };
    let v = consent::verify_consent(&message, &signature, &ctx)?;
    let entry = shared
        .addon_grants
        .iter()
        .find(|a| a.running && a.manifest.id == v.consent.plugin)
        .ok_or_else(|| Refusal::UnknownAddon(v.consent.plugin.to_string()))?;
    let signer = DeviceId::from_hex(&v.consent.signer)
        .ok_or_else(|| Refusal::Malformed("the signer isn't a device id".into()))?;
    // What the answer shows, built before anything changes: once the consent is stored, the
    // answer can't fail.
    let stored = StoredConsent {
        plugin: v.consent.plugin.clone(),
        signer: v.consent.signer.clone(),
        signed_at: v.consent.signed_at,
        version: v.consent.version.clone(),
        manifest_sha256: v.consent.manifest_sha256,
        nonce: v.consent.nonce,
        message: Vec::new(),
        signature: Vec::new(),
        applied_at: now_ms,
    };
    let name = signer_name(&conn, &v.consent.signer).map_err(Refused::unavailable)?;
    let answer = describe(
        entry,
        Some(InForce {
            row: &stored,
            signer_name: name,
            grants: Some(&v.grants),
        }),
        Some(v.consent.nonce),
    )
    .map_err(Refused::unavailable)?;
    let (grants, origins, models_cloud) =
        dn_addon_consent::load::from_signed(&entry.manifest, Some(&v.grants));
    let mut unreadable = None;
    let applied = dn_addon_consent::consent::apply_consent(
        &conn,
        &v.consent,
        now_ms,
        // Step 3 again, on the open transaction: a removal that committed since refuses it.
        |tx| match signer_holds::<consent::AddonConsent>(tx, signer, v.consent.signed_at) {
            Ok(holds) => holds,
            Err(e) => {
                unreadable = Some(e);
                false
            }
        },
        // In force once committed, before `apply_consent` returns: `conn` is still held, so
        // a removal can't come between the commit and the live grants.
        || {
            entry.set_in_force(
                grants,
                super::SignedExtras {
                    origins,
                    models_cloud,
                },
            )
        },
    );
    match (applied, unreadable) {
        (Ok(()), _) => Ok(answer),
        (Err(_), Some(cause)) => Err(Refused::unavailable(cause)),
        (Err(r), None) => Err(r.into()),
    }
}

/// `SetPaused` from `from`: checked, ordered and stored in one transaction with the
/// membership check, and the scheduler's flag set while the database is still held. A running
/// job isn't stopped; nothing new starts, and approved calls wait (as on a desktop).
pub(super) fn set_paused(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    let refuse = |code: &str, detail: Option<String>, log: &str| {
        eprintln!(
            "dn node: a pause from {} ({}) was refused ({code}): {log}",
            from.name, from.id
        );
        Message::SetPausedRefused {
            reason: code.to_owned(),
            detail,
        }
    };
    let (Some(message), Some(signature)) = (
        dn_sync::b64::decode(message),
        dn_sync::b64::decode(signature),
    ) else {
        return refuse(
            "malformed",
            Some("it isn't base64url".into()),
            "not base64url",
        );
    };
    if message.len() > dn_sync_engine::pause::MAX_MESSAGE {
        return refuse("malformed", Some("it's too big".into()), "too big");
    }
    let now_ms = dn_store::now_ms();
    let conn = lock(&shared.db);
    let ctx = dn_sync_engine::signed::Ctx {
        node: shared.keys.id(),
        devices: &conn,
        now_ms,
    };
    let result =
        dn_sync_engine::pause::verify(&message, &signature, &ctx).and_then(|(env, paused)| {
            // The flag is written inside the transaction: if it fails, nothing is kept.
            dn_sync_engine::pause::apply(
                &conn,
                &env,
                paused,
                now_ms,
                |tx, v| dn_jobs::store::set_paused(tx, v).map_err(|e| e.to_string()),
                |_| {},
            )
        });
    let name = result
        .as_ref()
        .ok()
        .and_then(|s| signer_name(&conn, &s.signer).ok().flatten());
    drop(conn);
    match result {
        Ok(held) => {
            if !held.paused {
                // Due jobs run at once, not at the scheduler's next look.
                shared.scheduler.wake();
            }
            eprintln!(
                "dn node: {} ({}) set background jobs {}",
                from.name,
                from.id,
                if held.paused { "paused" } else { "running" }
            );
            Message::SetPausedApplied {
                paused: held.paused,
                signer_name: name,
                at: held.signed_at,
            }
        }
        Err(r) => match r.code() {
            Some(code) => refuse(code, Some(r.to_string()), &r.to_string()),
            None => refuse(node_wire::UNAVAILABLE, None, &r.to_string()),
        },
    }
}

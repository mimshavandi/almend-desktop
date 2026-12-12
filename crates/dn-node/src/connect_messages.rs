//! The Connect server messages on the paired channel (protocol minor 6; design note
//! "Connect on the Node"): the list of the Node's servers, a desktop's signed
//! `dn-connect-server v1` and `dn-connect-remove v1`. The connection loop has already
//! checked that the sender is a current member.
//!
//! The Node checks a message itself (`dn_connect::server::verify`: its own catalogue key, the
//! entry taken from the catalogue the message carries) and applies it with
//! `dn_sync::signed::apply` in one transaction (`dn_connect::store`).

use super::{Shared, lock};
use dn_connect::store::{self, ApplyError};
use dn_connect::{Refusal, hex, remove, server};
use dn_sync::b64;
use dn_sync::signed::Ctx;
use dn_sync::transport::{self, Message, NodeConnectServer};

/// A refused message: its code, the sentence sent with it (none for `unavailable`), and what
/// the Node's log says.
struct Refused {
    code: &'static str,
    detail: Option<String>,
    log: String,
}

impl Refused {
    fn unavailable(cause: String) -> Self {
        Self {
            code: transport::UNAVAILABLE,
            detail: None,
            log: cause,
        }
    }

    fn said(code: &'static str, why: impl std::fmt::Display) -> Self {
        let why = why.to_string();
        Self {
            code,
            detail: Some(why.clone()),
            log: why,
        }
    }
}

impl From<Refusal> for Refused {
    fn from(r: Refusal) -> Self {
        match r.code() {
            transport::UNAVAILABLE => Self::unavailable(r.to_string()),
            code => Self::said(code, r),
        }
    }
}

impl From<ApplyError> for Refused {
    fn from(e: ApplyError) -> Self {
        match e.code() {
            Some(code) => Self::said(code, e),
            None => Self::unavailable(e.to_string()),
        }
    }
}

fn shown(s: store::StoredServer) -> NodeConnectServer {
    NodeConnectServer {
        server: s.server,
        serial: s.serial,
        client_id: s.client_id,
        tools_off: s.tools_off,
        signer: s.signer,
        signed_at: s.signed_at,
        revision: hex(&s.nonce),
        applied_at: s.applied_at,
    }
}

/// `ConnectServersRequest`: the Node's servers.
pub(super) fn list(shared: &Shared) -> Message {
    match store::list(&lock(&shared.db)) {
        Ok(rows) => Message::ConnectServers {
            servers: rows.into_iter().map(shown).collect(),
        },
        Err(e) => {
            eprintln!("dn node: listing the Connect servers failed: {e}");
            Message::Refused {
                reason: "The Node couldn't read its Connect servers. Try again.".into(),
            }
        }
    }
}

/// `ConnectServer` from `from`. Refused, nothing changes.
pub(super) fn add(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    answer(
        from,
        "add a server",
        checked(shared, message, signature, true),
    )
}

/// `ConnectRemove` from `from`. Refused, nothing changes.
pub(super) fn remove(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    answer(
        from,
        "remove a server",
        checked(shared, message, signature, false),
    )
}

fn answer(
    from: &dn_sync::Device,
    what: &str,
    result: Result<(String, Option<String>, String), Refused>,
) -> Message {
    match result {
        Ok((server, revision, signer)) => {
            eprintln!(
                "dn node: {signer} did {what}: {server} (sent by {} ({}))",
                from.name, from.id
            );
            Message::ConnectApplied { server, revision }
        }
        Err(r) => {
            eprintln!(
                "dn node: a message to {what} sent by {} ({}) was refused ({}): {}",
                from.name, from.id, r.code, r.log
            );
            Message::ConnectRefused {
                reason: r.code.to_owned(),
                detail: r.detail,
            }
        }
    }
}

/// Checks and applies one message; on success the server, its new revision (none after a
/// removal) and the signer.
fn checked(
    shared: &Shared,
    message: &str,
    signature: &str,
    is_add: bool,
) -> Result<(String, Option<String>, String), Refused> {
    let (Some(message), Some(signature)) = (b64::decode(message), b64::decode(signature)) else {
        return Err(Refused::said(
            "malformed",
            "the message or the signature isn't base64url",
        ));
    };
    // Too big is refused before the database is locked.
    if message.len() > dn_connect::MAX_MESSAGE {
        return Err(Refused::said(
            "malformed",
            format!(
                "it's {} bytes; the most is {}",
                message.len(),
                dn_connect::MAX_MESSAGE
            ),
        ));
    }
    let now_ms = dn_store::now_ms();
    let conn = lock(&shared.db);
    let ctx = Ctx {
        node: shared.keys.id(),
        devices: &conn,
        now_ms,
    };
    if is_add {
        let key = dn_connect::pinned_catalogue_key()
            .map_err(|e| Refused::unavailable(format!("the pinned catalogue key: {e}")))?
            .ok_or_else(|| {
                Refused::said(
                    "no_catalogue_key",
                    "this Node's build has no catalogue key, so it can't check a server",
                )
            })?;
        let last_serial =
            store::last_serial(&conn).map_err(|e| Refused::unavailable(e.to_string()))?;
        let v = server::verify(
            &message,
            &signature,
            &server::VerifyCtx {
                envelope: ctx,
                catalogue_key: &key,
                last_serial,
            },
        )?;
        store::apply_server(&conn, &message, &signature, &v, now_ms, || {})?;
        Ok((
            v.entry.id,
            Some(hex(&v.envelope.nonce)),
            v.envelope.signer.to_hex(),
        ))
    } else {
        let (envelope, name) = remove::verify(&message, &signature, &ctx)?;
        store::apply_remove(&conn, &envelope, &name, now_ms, || {})?;
        Ok((name, None, envelope.signer.to_hex()))
    }
}

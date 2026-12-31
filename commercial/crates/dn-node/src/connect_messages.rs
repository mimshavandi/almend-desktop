// SPDX-License-Identifier: Elastic-2.0
//! The Connect server messages on the paired channel (protocol minor 6; design note
//! "Connect on the Node"): the list of the Node's servers, a desktop's signed
//! `dn-connect-server v1` and `dn-connect-remove v1`. The connection loop has already
//! checked that the sender is a current member.
//!
//! The Node checks a message itself (`dn_connect::server::verify`: its own catalogue key, the
//! entry taken from the catalogue the message carries) and applies it with
//! `dn_sync_engine::signed::apply` in one transaction (`dn_connect::store`).

use super::{Shared, lock};
use dn_connect::store::{self, ApplyError};
use dn_connect::{Refusal, hex, remove, server};
use dn_sync::b64;
use dn_sync::transport::{Message, NodeConnectServer};
use dn_sync_engine::node_wire;
use dn_sync_engine::signed::Ctx;

/// What an applied message returns: the server, its new revision (none after a removal), the
/// signer, and something the person must do themselves.
type Applied = (String, Option<String>, String, Option<String>);

/// A refused message: its code, the sentence sent with it (none for `unavailable`), and what
/// the Node's log says.
pub(super) struct Refused {
    pub(super) code: &'static str,
    pub(super) detail: Option<String>,
    pub(super) log: String,
}

impl Refused {
    pub(super) fn unavailable(cause: String) -> Self {
        Self {
            code: node_wire::UNAVAILABLE,
            detail: None,
            log: cause,
        }
    }

    /// A refusal whose person-facing sentence is `shown` and whose log line is `log`.
    pub(super) fn said_with(code: &'static str, shown: &str, log: impl std::fmt::Display) -> Self {
        Self {
            code,
            detail: Some(shown.to_owned()),
            log: log.to_string(),
        }
    }

    pub(super) fn said(code: &'static str, why: impl std::fmt::Display) -> Self {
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
            node_wire::UNAVAILABLE => Self::unavailable(r.to_string()),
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

fn shown(s: store::StoredServer, signed_in: bool) -> NodeConnectServer {
    NodeConnectServer {
        server: s.server,
        serial: s.serial,
        client_id: s.client_id,
        tools_off: s.tools_off,
        signer: s.signer,
        signed_at: s.signed_at,
        revision: hex(&s.nonce),
        applied_at: s.applied_at,
        signed_in,
    }
}

/// `ConnectServersRequest`: the Node's servers.
pub(super) fn list(shared: &Shared) -> Message {
    match store::list(&lock(&shared.db)) {
        Ok(rows) => Message::ConnectServers {
            servers: rows
                .into_iter()
                .map(|s| {
                    // A store that can't be read says "not signed in": the person is asked
                    // to sign in, and that says why if it still can't.
                    let id = dn_secrets::SecretId::mcp(dn_connect::oauth_secret_id(&s.server));
                    let signed_in = matches!(shared.secrets.get(&id), Ok(Some(_)));
                    shown(s, signed_in)
                })
                .collect(),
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
        shared,
        from,
        "add a server",
        checked(shared, message, signature),
    )
}

/// `ConnectRemove` from `from`. The server's tokens are revoked at its service (a service
/// that can't cancel the sign-in is a warning in the answer) and deleted first; if they
/// can't be deleted (the secret store is locked), the server stays so the removal can be
/// tried again.
pub(super) async fn remove(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    answer(
        shared,
        from,
        "remove a server",
        removed(shared, message, signature).await,
    )
}

fn answer(
    shared: &Shared,
    from: &dn_sync::Device,
    what: &str,
    result: Result<Applied, Refused>,
) -> Message {
    match result {
        Ok((server, revision, signer, warning)) => {
            shared.tools.changed();
            eprintln!(
                "dn node: {signer} did {what}: {server} (sent by {} ({}))",
                from.name, from.id
            );
            Message::ConnectApplied {
                server,
                revision,
                warning,
            }
        }
        Err(r) => refusal(from, what, r),
    }
}

/// The answer to a refused message, and the Node's log line.
pub(super) fn refusal(from: &dn_sync::Device, what: &str, r: Refused) -> Message {
    eprintln!(
        "dn node: a message to {what} sent by {} ({}) was refused ({}): {}",
        from.name, from.id, r.code, r.log
    );
    Message::ConnectRefused {
        reason: r.code.to_owned(),
        detail: r.detail,
    }
}

/// The message and its signature, base64url decoded; too big is refused before the database
/// is locked.
pub(super) fn decode(message: &str, signature: &str) -> Result<(Vec<u8>, Vec<u8>), Refused> {
    let (Some(message), Some(signature)) = (b64::decode(message), b64::decode(signature)) else {
        return Err(Refused::said(
            "malformed",
            "the message or the signature isn't base64url",
        ));
    };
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
    Ok((message, signature))
}

/// The catalogue key this build pins.
pub(super) fn pinned_key() -> Result<[u8; 32], Refused> {
    dn_connect::pinned_catalogue_key()
        .map_err(|e| Refused::unavailable(format!("the pinned catalogue key: {e}")))?
        .ok_or_else(|| {
            Refused::said(
                "no_catalogue_key",
                "this Node's build has no catalogue key, so it can't check a server",
            )
        })
}

/// Checks and applies a `dn-connect-server v1`; on success the server, its new revision and
/// the signer.
fn checked(shared: &Shared, message: &str, signature: &str) -> Result<Applied, Refused> {
    let (message, signature) = decode(message, signature)?;
    let now_ms = dn_store::now_ms();
    let key = pinned_key()?;
    let conn = lock(&shared.db);
    let ctx = Ctx {
        node: shared.keys.id(),
        devices: &conn,
        now_ms,
    };
    let last_serial = store::last_serial(&conn).map_err(|e| Refused::unavailable(e.to_string()))?;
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
        None,
    ))
}

/// Checks a removal, ends the server's sign-in at its service, deletes the tokens, then
/// removes the server. A service that can't cancel the sign-in doesn't stop it (the answer
/// carries a warning); tokens that can't be deleted do (nothing was removed, and the same
/// message can be sent again).
async fn removed(shared: &Shared, message: &str, signature: &str) -> Result<Applied, Refused> {
    let (message, signature) = decode(message, signature)?;
    let (envelope, name, target) = {
        let conn = lock(&shared.db);
        let ctx = Ctx {
            node: shared.keys.id(),
            devices: &conn,
            now_ms: dn_store::now_ms(),
        };
        let (envelope, name) = remove::verify(&message, &signature, &ctx)?;
        let target =
            match store::get(&conn, &name).map_err(|e| Refused::unavailable(e.to_string()))? {
                // Only the catalogue is checked, not the signer: a removal works after the
                // desktop that added the server has left.
                Some(s) => Some(server::stored_entry(&s.message, &pinned_key()?)?),
                None => None,
            };
        (envelope, name, target)
    };
    // One at a time with a sign-in finishing for this server.
    let _one_at_a_time = super::connect_signin::server_lock(&name).await;
    // A stale or replayed removal is refused before anything is ended at the service.
    store::check_remove(&lock(&shared.db), &envelope, &name, dn_store::now_ms())?;
    let warning = match &target {
        Some(entry) => end_sign_in(shared, entry).await?,
        None => None,
    };
    let conn = lock(&shared.db);
    store::apply_remove(&conn, &envelope, &name, dn_store::now_ms(), || {})?;
    // A sign-in still waiting for this server is over with it.
    shared.signins.forget_server(&name);
    Ok((name, None, envelope.signer.to_hex(), warning))
}

/// Revokes a server's tokens at its service and deletes them from the Node's secret store.
/// The service not cancelling is a warning, not an error: the tokens are deleted all the
/// same. An error means they couldn't be deleted, and the server stays; a locked secret
/// store is checked first, so it asks nothing of the service either.
async fn end_sign_in(
    shared: &Shared,
    entry: &dn_tools::catalogue::Entry,
) -> Result<Option<String>, Refused> {
    let config = dn_connect::mcp_config(entry);
    let node = &shared.base.name;
    unlocked(&*shared.secrets, &entry.id, node, &entry.service)?;
    let oauth = super::connect_signin::oauth(shared);
    let ask = std::time::Duration::from_secs(30);
    // A broken server must always be removable: a service that can't cancel the sign-in
    // (no way to, an error, no answer) is said to the person, and the Node's tokens are
    // deleted all the same.
    let warning = match tokio::time::timeout(ask, oauth.revoke(&config)).await {
        Ok(Ok(dn_tools::oauth::Revoked::Done | dn_tools::oauth::Revoked::NothingStored)) => None,
        Ok(Ok(dn_tools::oauth::Revoked::NoEndpoint)) => {
            eprintln!("dn node: {} has no way to cancel the sign-in", entry.id);
            Some(no_revocation_warning(&entry.service))
        }
        Ok(Err(e)) => {
            eprintln!("dn node: couldn't cancel the sign-in to {}: {e}", entry.id);
            Some(no_revocation_warning(&entry.service))
        }
        Err(_) => {
            eprintln!("dn node: {} didn't answer to the cancelling", entry.id);
            Some(no_revocation_warning(&entry.service))
        }
    };
    oauth.sign_out(&config).await.map_err(|e| {
        Refused::said_with(
            "tokens_not_deleted",
            &format!(
                "{node} couldn't delete {}'s sign-in, so nothing was removed. Try again.",
                entry.service
            ),
            e.to_string(),
        )
    })?;
    Ok(warning)
}

/// A locked secret store keeps the server, so no tokens are orphaned and the removal can be
/// tried again once it is unlocked.
fn unlocked(
    secrets: &dyn dn_secrets::SecretStore,
    server: &str,
    node: &str,
    service: &str,
) -> Result<(), Refused> {
    let id = dn_secrets::SecretId::mcp(dn_connect::oauth_secret_id(server));
    match secrets.get(&id) {
        Err(dn_secrets::SecretError::Locked) => Err(Refused::said(
            "store_locked",
            format!(
                "{node}'s secret store is locked, so Almend couldn't remove {service}'s sign-in. \
                 Unlock it and try again."
            ),
        )),
        // Other errors surface where the tokens are deleted.
        _ => Ok(()),
    }
}

/// What a person does themselves when a service can't cancel a sign-in.
pub(crate) fn no_revocation_warning(service: &str) -> String {
    format!(
        "Almend couldn't cancel this sign-in at {service}; remove Almend's access in your \
         {service} account settings"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Locked;
    impl dn_secrets::SecretStore for Locked {
        fn get(
            &self,
            _: &dn_secrets::SecretId,
        ) -> Result<Option<dn_secrets::Secret>, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Locked)
        }
        fn set(
            &self,
            _: &dn_secrets::SecretId,
            _: &dn_secrets::Secret,
        ) -> Result<(), dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Locked)
        }
        fn delete(&self, _: &dn_secrets::SecretId) -> Result<bool, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Locked)
        }
    }

    /// A locked store refuses with the sentence, before the service is asked anything.
    #[test]
    fn a_locked_secret_store_keeps_the_server_with_a_sentence() {
        let r = unlocked(&Locked, "linear", "Home server", "Linear").unwrap_err();
        assert_eq!(r.code, "store_locked");
        assert_eq!(
            r.detail.as_deref(),
            Some(
                "Home server's secret store is locked, so Almend couldn't remove Linear's \
                 sign-in. Unlock it and try again."
            )
        );
    }
}

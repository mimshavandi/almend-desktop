//! Connect on the paired Node (ADR-0018; design note "Connect on the Node"): adding a
//! reviewed service to the Node, signing the Node in to it, and removing it again.
//!
//! This computer signs what the person chose, and sends it once to the Node, which checks
//! it again and answers. Nothing is shown as done before the Node says so. The Node signs in
//! on its own: it starts the sign-in and keeps the tokens in its own secret store; this
//! computer only carries the browser step (it opens the address the Node signed, receives the
//! redirect on a loopback port, and seals the result to the Node). No token of this computer
//! is sent anywhere.

use crate::commands::AppStateRef;
use crate::connect::EntryExt;
use crate::error::{IpcError, IpcResult};
use dn_connect::remove::RemoveBody;
use dn_connect::server::ServerBody;
use dn_connect::signin::{self, CallbackBody, SigninBody};
use dn_sync::transport::{self, ConnectOutcome, SigninStartOutcome};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;

/// How long to wait for the Node's answer once a message has left.
const ANSWER: Duration = Duration::from_secs(30);
/// How long the browser step may take. The Node keeps a sign-in for ten minutes.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// One service on the Node, as the Node reports it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NodeServer {
    pub server: String,
    /// The Node holds a sign-in to the service.
    pub signed_in: bool,
}

/// What the Connect card shows under each row, from the Node (asked now, nothing kept).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NodeConnect {
    pub node: String,
    pub servers: Vec<NodeServer>,
}

/// What a change on the Node came to: its warning, if the service couldn't cancel the
/// sign-in (the server is removed all the same).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NodeConnectDone {
    pub warning: Option<String>,
}

/// Sign-ins the person may cancel, by server id.
fn waiting() -> &'static Mutex<HashMap<String, Arc<Notify>>> {
    static W: OnceLock<Mutex<HashMap<String, Arc<Notify>>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

fn unix_nonce() -> IpcResult<[u8; 16]> {
    dn_sync::change::GroupId::random()
        .map(|g| g.0)
        .map_err(|e| IpcError::new("node", e.to_string()))
}

fn unhex16(s: &str) -> Option<[u8; 16]> {
    let b = s.as_bytes();
    if b.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, pair) in b.chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The words for a message that left and wasn't answered: it may still apply.
fn unconfirmed(node: &str) -> IpcError {
    IpcError::new(
        "node_unconfirmed",
        format!(
            "{node} hasn't confirmed. It applies the change only if it arrives within 10 minutes."
        ),
    )
}

fn refused(reason: String, detail: Option<String>) -> IpcError {
    if reason == transport::UNAVAILABLE {
        return IpcError::new(
            "node_unavailable",
            "The Node couldn't check it just now. Nothing changed. Try again.",
        );
    }
    IpcError::new(
        "node_refused",
        detail.unwrap_or_else(|| format!("refused ({reason})")),
    )
}

/// A Node's answer to a Connect message: done (with its warning), or why not.
fn done(
    sent: Result<dn_sync::Result<ConnectOutcome>, tokio::time::error::Elapsed>,
    node: &str,
) -> IpcResult<NodeConnectDone> {
    match sent {
        Ok(Ok(ConnectOutcome::Applied { warning, .. })) => Ok(NodeConnectDone { warning }),
        Ok(Ok(ConnectOutcome::Refused { reason, detail })) => Err(refused(reason, detail)),
        Ok(Err(dn_sync::SyncError::Refused(reason))) => Err(IpcError::new("node_refused", reason)),
        Ok(Err(dn_sync::SyncError::NodeTooOld { .. })) => Err(IpcError::new(
            "node_version",
            "Your Node is too old to connect services. Update it.",
        )),
        // The message may have left: no answer isn't a no.
        Ok(Err(_)) | Err(_) => Err(unconfirmed(node)),
    }
}

fn entry(id: &str) -> IpcResult<dn_tools::catalogue::Entry> {
    let cat = crate::connect::load().map_err(|e| crate::connect::unavailable(&e))?;
    cat.entries
        .into_iter()
        .find(|e| e.id == id && e.offered())
        .ok_or_else(|| IpcError::new("not_found", "That service isn't in the list any more."))
}

/// An entry a Node can take now (phase 1): offered, signing in in the browser, and with no
/// data rules, whose content can't be kept off the Node's disk. Adding and signing in both
/// ask; removal never does.
fn takes(id: &str) -> IpcResult<dn_tools::catalogue::Entry> {
    let e = entry(id)?;
    if e.provider().is_some() || e.data_rules.is_some() {
        return Err(IpcError::invalid(format!(
            "{} isn't available on a Node yet.",
            e.service
        )));
    }
    Ok(e)
}

/// The services the paired Node has, and whether it is signed in to each.
#[tauri::command]
pub async fn node_connect_servers(state: AppStateRef<'_>) -> IpcResult<NodeConnect> {
    let (_, link, mut ch) = crate::node::member_channel(state.inner()).await?;
    let answer = transport::request_connect_servers(&mut ch).await;
    let _ = ch.close().await;
    let servers = answer.map_err(|e| crate::node::channel_problem(&link, &e))?;
    Ok(NodeConnect {
        node: link.node.name.clone(),
        servers: servers
            .into_iter()
            .map(|s| NodeServer {
                server: s.server,
                signed_in: s.signed_in,
            })
            .collect(),
    })
}

/// Adds a reviewed service to the Node: the entry as shipped with this app, signed by the
/// person's own key. The Node checks the catalogue against its own pinned key.
#[tauri::command]
pub async fn node_connect_add(
    state: AppStateRef<'_>,
    entry_id: String,
) -> IpcResult<NodeConnectDone> {
    let e = takes(&entry_id)?;
    let (catalogue, catalogue_sig) =
        crate::connect::shipped().map_err(|e| crate::connect::unavailable(&e))?;
    let (keys, link, mut ch) = crate::node::member_channel(state.inner()).await?;
    let body = ServerBody {
        node: link.node.id,
        signer: keys.id(),
        signed_at: dn_store::now_ms(),
        nonce: unix_nonce()?,
        replaces: None,
        catalogue,
        catalogue_sig,
        entry: e.id.clone(),
        client_id: None,
        tools_off: Vec::new(),
    };
    let (message, signature) = body.sign(&keys).map_err(|e| IpcError::new("node", e))?;
    let sent = tokio::time::timeout(
        ANSWER,
        transport::send_connect_server(&mut ch, &message, &signature),
    )
    .await;
    let _ = ch.close().await;
    done(sent, &link.node.name)
}

/// Removes a service from the Node: its sign-in is ended and its tokens deleted there. A
/// service that can't cancel the sign-in doesn't stop it: the answer carries a warning.
#[tauri::command]
pub async fn node_connect_remove(
    state: AppStateRef<'_>,
    server: String,
) -> IpcResult<NodeConnectDone> {
    let (keys, link, mut ch) = crate::node::member_channel(state.inner()).await?;
    let result = async {
        // The revision the Node holds now, so the removal names what the person saw.
        let servers = transport::request_connect_servers(&mut ch)
            .await
            .map_err(|e| match e {
                dn_sync::SyncError::Refused(reason) => IpcError::new("node_refused", reason),
                // The Node can't be asked now: nothing changed, and removal can be tried again.
                _ => IpcError::new(
                    "node_offline",
                    format!(
                        "{} is offline. Try again when {} is back.",
                        link.node.name, link.node.name
                    ),
                ),
            })?;
        let Some(current) = servers.iter().find(|s| s.server == server) else {
            return Err(IpcError::new(
                "node_refused",
                "The Node doesn't have that service any more.",
            ));
        };
        let replaces = unhex16(&current.revision).ok_or_else(|| {
            IpcError::new("node", "The Node sent a revision this app can't read.")
        })?;
        let body = RemoveBody {
            node: link.node.id,
            signer: keys.id(),
            signed_at: dn_store::now_ms(),
            nonce: unix_nonce()?,
            replaces: Some(replaces),
            server: server.clone(),
        };
        let (message, signature) = body.sign(&keys).map_err(|e| IpcError::new("node", e))?;
        let sent = tokio::time::timeout(
            ANSWER,
            transport::send_connect_remove(&mut ch, &message, &signature),
        )
        .await;
        done(sent, &link.node.name)
    }
    .await;
    let _ = ch.close().await;
    result
}

/// Ends the browser step of a sign-in the person started.
#[tauri::command]
pub async fn node_connect_cancel_signin(server: String) -> IpcResult<()> {
    if let Some(n) = waiting()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&server)
    {
        n.notify_one();
    }
    Ok(())
}

/// Signs the Node in to a service it has: the Node starts the sign-in and signs the address
/// to open; this computer opens it (only if it is https, on the service's own host, and the
/// Node's), receives the redirect on a loopback port, and seals it to the Node, which
/// finishes the sign-in itself.
#[tauri::command]
pub async fn node_connect_signin(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    server: String,
) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let e = takes(&server)?;
    let host = dn_connect::server_host(&e.server.url).ok_or_else(|| {
        IpcError::new(
            "sign_in",
            "That service's address can't be used for sign-in.",
        )
    })?;
    let cancel = Arc::new(Notify::new());
    waiting()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(server.clone(), cancel.clone());
    let result = async {
        let redirect = dn_tools::LoopbackRedirect::bind().await.map_err(|e| {
            tracing::warn!("node sign-in loopback: {e}");
            IpcError::new("unavailable", "Couldn't start sign-in. Try again.")
        })?;
        let (keys, link, mut ch) = crate::node::member_channel(state.inner()).await?;
        let body = SigninBody {
            node: link.node.id,
            signer: keys.id(),
            signed_at: dn_store::now_ms(),
            nonce: unix_nonce()?,
            server: server.clone(),
            redirect_uri: redirect.redirect_uri().to_owned(),
        };
        let (message, signature) = body.sign(&keys).map_err(|e| IpcError::new("node", e))?;
        let started = tokio::time::timeout(
            ANSWER,
            transport::send_connect_signin(&mut ch, &message, &signature),
        )
        .await;
        let _ = ch.close().await;
        let (signin_id, url_message, url_signature) = match started {
            Ok(Ok(SigninStartOutcome::Started {
                signin_id,
                url_message,
                url_signature,
            })) => (signin_id, url_message, url_signature),
            Ok(Ok(SigninStartOutcome::Refused { reason, detail })) => {
                return Err(refused(reason, detail));
            }
            Ok(Err(dn_sync::SyncError::Refused(reason))) => {
                return Err(IpcError::new("node_refused", reason));
            }
            Ok(Err(e)) => return Err(crate::node::channel_problem(&link, &e)),
            Err(_) => {
                return Err(IpcError::new(
                    "node_unavailable",
                    format!(
                        "{} didn't answer. Nothing changed. Try again.",
                        link.node.name
                    ),
                ));
            }
        };
        let id = unhex16(&signin_id).ok_or_else(|| {
            IpcError::new("node", "The Node sent a sign-in id this app can't read.")
        })?;
        // The address came from this person's own Node, for this sign-in, and is on the
        // service's own host.
        let auth =
            signin::verify_auth_url(&link.node.keys, &url_message, &url_signature, &server, &id)
                .map_err(|e| {
                    tracing::warn!("node sign-in address for `{server}`: {e}");
                    IpcError::new(
                        "sign_in",
                        "The Node's sign-in address couldn't be checked, so Almend didn't open it.",
                    )
                })?;
        if !signin::url_is_on_host(&auth.url, &host) || !crate::mcp::safe_sign_in_url(&auth.url) {
            tracing::warn!("refusing a sign-in address off {host} for `{server}`");
            return Err(IpcError::new(
                "sign_in",
                format!(
                    "The sign-in page isn't a secure address on {host}, so Almend didn't open it."
                ),
            ));
        }
        let state_param = url::Url::parse(&auth.url)
            .ok()
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.into_owned())
            })
            .ok_or_else(|| IpcError::new("sign_in", "Sign-in couldn't start safely. Try again."))?;
        app.opener()
            .open_url(&auth.url, None::<&str>)
            .map_err(|e| {
                tracing::warn!("could not open the browser: {e}");
                IpcError::new("unavailable", "Couldn't open your browser.")
            })?;
        let callback = tokio::select! {
            r = redirect.wait_timeout(&state_param, SIGN_IN_TIMEOUT) => r.map_err(|_| {
                IpcError::new("timeout", "Sign-in took too long. Try again.")
            })?,
            () = cancel.notified() => {
                return Err(IpcError::new("cancelled", "Sign-in was cancelled."));
            }
        };
        let sealed = signin::seal_callback(&link.node.keys, &id, &callback)
            .map_err(|e| IpcError::new("node", e))?;
        let body = CallbackBody {
            node: link.node.id,
            signer: keys.id(),
            signed_at: dn_store::now_ms(),
            nonce: unix_nonce()?,
            server: server.clone(),
            signin_id: id,
            sealed_sha256: signin::sealed_sha256(&sealed),
        };
        let (message, signature) = body.sign(&keys).map_err(|e| IpcError::new("node", e))?;
        // A new connection: the browser step may have taken minutes.
        let (_, _, mut ch) = crate::node::member_channel(state.inner()).await?;
        let sent = tokio::time::timeout(
            ANSWER,
            transport::send_connect_callback(
                &mut ch,
                &message,
                &signature,
                &sealed.enc,
                &sealed.ciphertext,
            ),
        )
        .await;
        let _ = ch.close().await;
        done(sent, &link.node.name).map(|_| ())
    }
    .await;
    waiting()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&server);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signin_id_reads_back_only_as_32_hex_digits() {
        assert_eq!(
            unhex16("000102030405060708090a0b0c0d0e0f"),
            Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])
        );
        assert_eq!(unhex16("0001"), None);
        assert_eq!(unhex16("zz0102030405060708090a0b0c0d0e0f"), None);
    }

    #[test]
    fn the_nodes_words_reach_the_person_and_unavailable_says_nothing_changed() {
        let e = refused("bad_entry".into(), Some("No such service.".into()));
        assert_eq!(
            (e.code, e.message.as_str()),
            ("node_refused", "No such service.")
        );
        let e = refused(transport::UNAVAILABLE.into(), None);
        assert_eq!(e.code, "node_unavailable");
    }

    #[test]
    fn a_warning_from_the_node_is_passed_on_and_no_answer_is_unconfirmed() {
        let applied = ConnectOutcome::Applied {
            server: "x".into(),
            revision: None,
            warning: Some("w".into()),
        };
        let ok = done(Ok(Ok(applied)), "Home").unwrap();
        assert_eq!(ok.warning.as_deref(), Some("w"));
        let late = done(Ok(Err(dn_sync::SyncError::Protocol("x"))), "Home").unwrap_err();
        assert_eq!(late.code, "node_unconfirmed");
    }
}

//! The Node's own sign-in to a Connect server, relayed through a paired desktop (protocol
//! minor 7; design note "Connect on the Node", section 2).
//!
//! 1. `ConnectSigninStart`: the Node checks the signed `dn-connect-signin v1`, re-checks the
//!    stored server from what was signed, and starts the sign-in itself
//!    (`OAuthManager::begin`). It keeps the pending sign-in in memory for ten minutes and
//!    answers with the authorization address, **signed by the Node**.
//! 2. `ConnectCallback`: the desktop's signed `dn-connect-callback v1` and the callback
//!    address sealed to the Node. The Node opens it and, in the one transaction that records
//!    the message's nonce, takes the pending sign-in out of memory and checks the callback
//!    against it (`dn_connect::signin::check_callback`). Only then does it exchange the code.
//!
//! The PKCE verifier and the tokens never leave the Node: the tokens are written by the OAuth
//! library to the Node's own secret store, under `mcp.<id>.oauth`, and no message carries
//! them. A server's removal revokes them at the service first (`connect_messages`).

use super::connect_messages::{Refused, decode, pinned_key, refusal};
use super::{Shared, lock};
use dn_connect::signin::{self, AuthUrl, PendingSignin};
use dn_connect::{Refusal, hex, server, store};
use dn_sync::b64;
use dn_sync::seal::Sealed;
use dn_sync::signed::Ctx;
use dn_sync::transport::Message;
use dn_tools::OAuthManager;
use dn_tools::oauth::PendingAuthorization;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// A sign-in waits this long for its callback.
const SIGNIN_MS: i64 = 10 * 60 * 1000;
/// Sign-ins waiting at once, over all servers.
const MAX_PENDING: usize = 8;
/// The most the Node waits for a service to answer.
const NETWORK: Duration = Duration::from_secs(30);

struct Live {
    pending: PendingSignin,
    auth: PendingAuthorization,
}

/// The sign-ins the Node started and is waiting on. Memory only: a restart ends them.
#[derive(Default)]
pub(super) struct Signins(Mutex<HashMap<[u8; 16], Live>>);

impl Signins {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 16], Live>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Adds one, replacing any other for the same server and dropping those out of time.
    fn insert(&self, live: Live, now_ms: i64) -> Result<(), Refused> {
        let mut map = self.map();
        map.retain(|_, l| {
            l.pending.expires_at >= now_ms && l.pending.server != live.pending.server
        });
        if map.len() >= MAX_PENDING {
            return Err(Refused::said(
                "busy",
                "the Node is already waiting on several sign-ins; try again in a few minutes",
            ));
        }
        map.insert(live.pending.id, live);
        Ok(())
    }

    fn take(&self, id: &[u8; 16]) -> Option<Live> {
        self.map().remove(id)
    }
}

/// One lock per server: a sign-in finishing and a removal never overlap, so tokens are never
/// written for a server that was removed, and never left unrevoked by a removal in between.
pub(super) async fn server_lock(server: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static LOCKS: std::sync::OnceLock<
        Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let lock = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(server.to_owned())
        .or_default()
        .clone();
    lock.lock_owned().await
}

pub(super) fn oauth(shared: &Shared) -> OAuthManager {
    OAuthManager::new(std::sync::Arc::new(dn_tools::DnSecrets(
        shared.secrets.clone(),
    )))
    .named("Almend Node")
}

/// `ConnectSigninStart` from `from`.
pub(super) async fn start(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
) -> Message {
    match started(shared, message, signature).await {
        Ok((server, signer, reply)) => {
            eprintln!(
                "dn node: {signer} started a sign-in to {server} (sent by {} ({}))",
                from.name, from.id
            );
            reply
        }
        Err(r) => refusal(from, "start a sign-in", r),
    }
}

async fn started(
    shared: &Shared,
    message: &str,
    signature: &str,
) -> Result<(String, String, Message), Refused> {
    let (message, signature) = decode(message, signature)?;
    let key = pinned_key()?;
    let now_ms = dn_store::now_ms();
    let (envelope, p, entry) = {
        let conn = lock(&shared.db);
        let ctx = Ctx {
            node: shared.keys.id(),
            devices: &conn,
            now_ms,
        };
        let (envelope, p) = signin::verify_signin(&message, &signature, &ctx)?;
        let stored = store::get(&conn, &p.server)
            .map_err(|e| Refused::unavailable(e.to_string()))?
            .ok_or_else(|| {
                Refused::said(
                    "unknown_server",
                    format!("the Node has no server `{}`", p.server),
                )
            })?;
        let v = server::reverify(&stored.message, &stored.signature, &ctx, &key)?;
        store::apply_signin(&conn, &envelope, now_ms)?;
        (envelope, p, v.entry)
    };
    let config = dn_connect::mcp_config(&entry);
    let auth = timeout(oauth(shared).begin(&config, &p.redirect_uri))
        .await?
        .map_err(|e| {
            Refused::said_with(
                "sign_in_failed",
                "The service didn't start a sign-in. Try again.",
                e.to_string(),
            )
        })?;
    let url = auth.authorize_url().to_owned();
    let state = auth.state().ok_or_else(|| {
        Refused::unavailable("the service's authorization address has no state".into())
    })?;
    if url.len() > signin::MAX_AUTH_URL {
        return Err(Refused::unavailable(
            "the authorization address is too long".into(),
        ));
    }
    let id = signin::new_signin_id().map_err(Refused::unavailable)?;
    let live = Live {
        pending: PendingSignin {
            id,
            server: p.server.clone(),
            signer: envelope.signer,
            redirect_uri: p.redirect_uri,
            state,
            // The OAuth library keeps the PKCE verifier inside `auth`; it is never copied.
            verifier: String::new(),
            expires_at: now_ms + SIGNIN_MS,
        },
        auth,
    };
    shared.signins.insert(live, now_ms)?;
    let (m, s) = AuthUrl {
        node: shared.keys.id(),
        signin_id: id,
        server: p.server.clone(),
        url,
    }
    .sign(&shared.keys);
    Ok((
        p.server,
        envelope.signer.to_hex(),
        Message::ConnectSigninStarted {
            signin_id: hex(&id),
            url_message: b64::encode(&m),
            url_signature: b64::encode(&s),
        },
    ))
}

/// `ConnectCallback` from `from`.
pub(super) async fn callback(
    shared: &Shared,
    from: &dn_sync::Device,
    message: &str,
    signature: &str,
    enc: &str,
    ciphertext: &str,
) -> Message {
    match finished(shared, message, signature, enc, ciphertext).await {
        Ok((server, signer)) => {
            shared.tools.changed();
            eprintln!(
                "dn node: {signer} finished the sign-in to {server}; the Node holds the tokens \
                 (sent by {} ({}))",
                from.name, from.id
            );
            Message::ConnectApplied {
                server,
                revision: None,
            }
        }
        Err(r) => refusal(from, "finish a sign-in", r),
    }
}

async fn finished(
    shared: &Shared,
    message: &str,
    signature: &str,
    enc: &str,
    ciphertext: &str,
) -> Result<(String, String), Refused> {
    let (message, signature) = decode(message, signature)?;
    let (Some(enc), Some(ciphertext)) = (b64::decode(enc), b64::decode(ciphertext)) else {
        return Err(Refused::said(
            "malformed",
            "the sealed callback isn't base64url",
        ));
    };
    let sealed = Sealed { enc, ciphertext };
    let now_ms = dn_store::now_ms();
    let (live, callback, signer) = {
        let conn = lock(&shared.db);
        let ctx = Ctx {
            node: shared.keys.id(),
            devices: &conn,
            now_ms,
        };
        let verified = signin::verify_callback(&message, &signature, &sealed, &ctx)?;
        let callback = signin::open_callback(&shared.keys, &verified.signin_id, &sealed)?;
        let mut taken = None;
        store::apply_callback(&conn, &verified.envelope, now_ms, || {
            // In the transaction that records the nonce: the pending sign-in is taken out
            // and checked, so a callback counts once. A refused one costs the sign-in too.
            let live = shared
                .signins
                .take(&verified.signin_id)
                .ok_or(Refusal::WrongSignin)?;
            signin::check_callback(&live.pending, &verified, &callback, now_ms)?;
            taken = Some(live);
            Ok(())
        })?;
        let live = taken.ok_or_else(|| Refused::unavailable("no sign-in after a check".into()))?;
        (live, callback, verified.envelope.signer.to_hex())
    };
    let server = live.pending.server.clone();
    let _one_at_a_time = server_lock(&server).await;
    // Under the server's lock a removal can't run, so what is checked now holds until the
    // tokens are written.
    let still_there = store::get(&lock(&shared.db), &server)
        .map_err(|e| Refused::unavailable(e.to_string()))?
        .is_some();
    if !still_there {
        return Err(Refused::said(
            "unknown_server",
            "the server was removed while signing in",
        ));
    }
    timeout(live.auth.complete(&callback)).await?.map_err(|e| {
        Refused::said_with(
            "sign_in_failed",
            "The service didn't accept the sign-in. Start it again.",
            e.to_string(),
        )
    })?;
    Ok((server, signer))
}

async fn timeout<T>(f: impl std::future::Future<Output = T>) -> Result<T, Refused> {
    tokio::time::timeout(NETWORK, f)
        .await
        .map_err(|_| Refused::unavailable("the service didn't answer in time".into()))
}

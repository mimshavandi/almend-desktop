// SPDX-License-Identifier: Elastic-2.0
//! The Node's messages on the paired channel (`dn_sync::transport`): what a paired device asks
//! the Node (add-ons, pause, held answers, Connect, activity, pairing another device) and the
//! Node's side of pairing. The channel itself, its handshake and the message enum are in the
//! free `dn-sync`, which the phone and the relay use too.

use dn_sync::pairing::LinkText;
use dn_sync::transport::*;
use dn_sync::{Result, SyncError, b64};
use tokio::io::{AsyncRead, AsyncWrite};

/// The first minor that applies a removal sent after the message: a device sends its earlier
/// removals again once the Node it talks to is at this minor or later.
pub const REMOVAL_MINOR: u16 = 8;

/// The first minor with `SetPaused`: a desktop sends it only to a Node at this minor or later.
pub const PAUSE_MINOR: u16 = 4;

/// The first minor with the add-on messages: a device sends them only to a Node at this
/// minor or later ([`request_addons`], [`send_addon_consent`]).
pub const ADDONS_MINOR: u16 = 2;

/// The first minor with `HeldAnswer`: a device sends it only to a Node at this minor or
/// later ([`send_held_answer`]).
pub const HELD_ANSWER_MINOR: u16 = 5;

/// The first minor with the Connect server messages ([`request_connect_servers`],
/// [`send_connect_server`], [`send_connect_remove`]).
pub const CONNECT_MINOR: u16 = 6;

/// The first minor with the Node's sign-in messages ([`send_connect_signin`],
/// [`send_connect_callback`]).
pub const CONNECT_SIGNIN_MINOR: u16 = 7;

/// The first minor with the activity messages ([`request_activity`],
/// [`send_activity_drop`]).
pub const ACTIVITY_MINOR: u16 = 9;

/// The first minor with the pairing messages ([`send_pair_start`], [`request_pair_progress`],
/// [`send_pair_answer`], [`send_pair_cancel`]).
pub const PAIR_MINOR: u16 = 11;

/// Most rows one `Activity` page carries, and the most bytes of them (a frame is
/// [`MAX_FRAME`] until sync is allowed).
pub const ACTIVITY_PAGE_ROWS: usize = 25;

pub const ACTIVITY_PAGE_BYTES: usize = 48 * 1024;

/// The refusal code for a pairing another one is open for.
pub const PAIR_BUSY: &str = "busy";

/// The refusal code for a pairing the licence doesn't allow.
pub const PAIR_LICENCE: &str = "licence";

/// The refusal code for a pairing the licence has no room for: every kind of device it allows
/// is already paired.
pub const PAIR_FULL: &str = "full";

/// The refusal code for a pairing a device of this kind may not open.
pub const PAIR_KIND: &str = "kind";

/// The refusal code for a consent the Node couldn't check now; the same request may work
/// later. The cause stays in the Node's log.
pub const UNAVAILABLE: &str = "unavailable";

/// What the Node answered a consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsentAnswer {
    /// Applied: the add-on as now in force.
    Applied(Box<NodeAddon>),
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

impl ConsentAnswer {
    /// Whether the same consent may work if sent again later (the Node was unavailable).
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Refused { reason, .. } if reason == UNAVAILABLE)
    }
}

fn addons_supported<S: AsyncRead + AsyncWrite + Unpin>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor() < ADDONS_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    Ok(())
}

/// The Node's answer to an add-ons request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAddonList {
    pub node: String,
    pub protocol_minor: u16,
    pub addons: Vec<NodeAddon>,
    /// Whether background jobs are paused (a Node below minor 4 reports `false`), and the
    /// device (hex id) and time (Unix ms) of the pause message that set it, if any.
    pub jobs_paused: bool,
    pub paused_by: Option<String>,
    pub paused_at: Option<i64>,
}

/// A device asks the Node on `channel` for its add-ons: its name, its protocol minor and
/// the list. A Node below [`ADDONS_MINOR`] is never asked: [`SyncError::NodeTooOld`].
pub async fn request_addons<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<(String, u16, Vec<NodeAddon>)> {
    let l = request_addon_list(channel).await?;
    Ok((l.node, l.protocol_minor, l.addons))
}

/// [`request_addons`], with the pause state too.
pub async fn request_addon_list<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<NodeAddonList> {
    addons_supported(channel)?;
    channel.send(&Message::AddonsRequest).await?;
    match channel.recv().await? {
        Message::Addons {
            node,
            protocol_minor,
            addons,
            jobs_paused,
            paused_by,
            paused_at,
        } => Ok(NodeAddonList {
            node,
            protocol_minor,
            addons,
            jobs_paused,
            paused_by,
            paused_at,
        }),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's add-ons")),
    }
}

/// A desktop sends a signed consent to the Node on `channel` and returns its answer. Sent
/// once: nothing is queued or sent again. A Node below [`ADDONS_MINOR`] is never sent it.
pub async fn send_addon_consent<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConsentAnswer> {
    addons_supported(channel)?;
    channel
        .send(&Message::AddonConsent {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::AddonConsentApplied { addon } => Ok(ConsentAnswer::Applied(addon)),
        Message::AddonConsentRefused { reason, detail } => {
            Ok(ConsentAnswer::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a consent",
        )),
    }
}

/// What the Node answered a held call's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldAnswerOutcome {
    /// Applied: the call's new state, `approved` or `denied`.
    Applied(String),
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

/// A desktop sends a signed answer to a held call to the Node on `channel` and returns its
/// answer. Sent once: nothing is queued or sent again. A Node below [`HELD_ANSWER_MINOR`] is
/// never sent it.
pub async fn send_held_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<HeldAnswerOutcome> {
    if channel.peer_minor() < HELD_ANSWER_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    channel
        .send(&Message::HeldAnswer {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::HeldAnswered { state } => Ok(HeldAnswerOutcome::Applied(state)),
        Message::HeldAnswerRefused { reason, detail } => {
            Ok(HeldAnswerOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a held call's answer",
        )),
    }
}

/// The state a pause message left in force, as the Node answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseApplied {
    pub paused: bool,
    pub signer_name: Option<String>,
    pub at: i64,
}

/// A desktop sends a signed pause or resume to the Node on `channel`. Sent once, never
/// queued. A Node below [`PAUSE_MINOR`] is never sent it: [`SyncError::NodeTooOld`].
/// `Ok(Ok(applied))` is the state now in force and who set it; `Ok(Err((reason, detail)))` a refusal.
pub async fn send_set_paused<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<std::result::Result<PauseApplied, (String, Option<String>)>> {
    if channel.peer_minor() < PAUSE_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    channel
        .send(&Message::SetPaused {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::SetPausedApplied {
            paused,
            signer_name,
            at,
        } => Ok(Ok(PauseApplied {
            paused,
            signer_name,
            at,
        })),
        Message::SetPausedRefused { reason, detail } => Ok(Err((reason, detail))),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's answer to a pause")),
    }
}

/// What a peer at minor 2 or later answers a message it can't read, naming its own version;
/// the channel stays open.
pub fn unreadable_refusal() -> Message {
    Message::Refused {
        reason: format!(
            "this device speaks protocol {PROTOCOL_MAJOR}.{PROTOCOL_MINOR} and can't read that \
             message; update it to use it"
        ),
    }
}

/// What the Node answered a Connect server message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectOutcome {
    /// Applied: the server, and its new revision (none after a removal).
    Applied {
        server: String,
        revision: Option<String>,
        warning: Option<String>,
    },
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn connect_supported<S: AsyncRead + AsyncWrite + Unpin>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor() < CONNECT_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    Ok(())
}

/// What the Node answered a sign-in start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigninStartOutcome {
    Started {
        signin_id: String,
        url_message: Vec<u8>,
        url_signature: Vec<u8>,
    },
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn signin_supported<S: AsyncRead + AsyncWrite + Unpin>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor() < CONNECT_SIGNIN_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    Ok(())
}

/// A desktop sends a signed `dn-connect-signin v1`: the Node starts its own sign-in. A Node
/// below [`CONNECT_SIGNIN_MINOR`] is never asked.
pub async fn send_connect_signin<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<SigninStartOutcome> {
    signin_supported(channel)?;
    channel
        .send(&Message::ConnectSigninStart {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::ConnectSigninStarted {
            signin_id,
            url_message,
            url_signature,
        } => Ok(SigninStartOutcome::Started {
            signin_id,
            url_message: b64::decode(&url_message)
                .ok_or(SyncError::Protocol("the sign-in address isn't base64url"))?,
            url_signature: b64::decode(&url_signature)
                .ok_or(SyncError::Protocol("the sign-in address isn't base64url"))?,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(SigninStartOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a sign-in start",
        )),
    }
}

/// A desktop sends the signed callback and the callback address sealed to the Node.
pub async fn send_connect_callback<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
    enc: &[u8],
    ciphertext: &[u8],
) -> Result<ConnectOutcome> {
    signin_supported(channel)?;
    channel
        .send(&Message::ConnectCallback {
            message: b64::encode(message),
            signature: b64::encode(signature),
            enc: b64::encode(enc),
            ciphertext: b64::encode(ciphertext),
        })
        .await?;
    match channel.recv().await? {
        Message::ConnectApplied {
            server,
            revision,
            warning,
        } => Ok(ConnectOutcome::Applied {
            server,
            revision,
            warning,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(ConnectOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a callback",
        )),
    }
}

/// A device asks the Node on `channel` for its Connect servers. A Node below
/// [`CONNECT_MINOR`] is never asked: [`SyncError::NodeTooOld`].
pub async fn request_connect_servers<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<Vec<NodeConnectServer>> {
    connect_supported(channel)?;
    channel.send(&Message::ConnectServersRequest).await?;
    match channel.recv().await? {
        Message::ConnectServers { servers } => Ok(servers),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's Connect servers")),
    }
}

fn activity_supported<S: AsyncRead + AsyncWrite + Unpin>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor() < ACTIVITY_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    Ok(())
}

/// A device asks the Node on `channel` for activity rows with an id above `after`. A Node
/// below [`ACTIVITY_MINOR`] is never asked: [`SyncError::NodeTooOld`]. The rows, whether more
/// remain, and the Node's clock (0: not sent).
pub async fn request_activity<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    after: i64,
    limit: u32,
) -> Result<(Vec<NodeActivityRow>, bool, i64)> {
    activity_supported(channel)?;
    channel
        .send(&Message::ActivityRequest { after, limit })
        .await?;
    match channel.recv().await? {
        Message::Activity { rows, more, now_ms } => Ok((rows, more, now_ms)),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's activity rows")),
    }
}

/// A device asks the Node to delete its activity rows up to a Delete made `age_ms` ago. How
/// many it deleted, and the highest row id among them.
pub async fn send_activity_drop<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    age_ms: i64,
) -> Result<(u64, i64)> {
    activity_supported(channel)?;
    channel.send(&Message::ActivityDrop { age_ms }).await?;
    match channel.recv().await? {
        Message::ActivityDropped { removed, up_to_id } => Ok((removed, up_to_id)),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to an activity drop",
        )),
    }
}

/// What the Node answered a pairing start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairStartOutcome {
    Offer {
        link: LinkText,
        expires_at: u64,
    },
    /// Refused, nothing opened: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn pair_supported<S: AsyncRead + AsyncWrite + Unpin>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor() < PAIR_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor(),
        });
    }
    Ok(())
}

/// A desktop asks the Node to open a pairing. A Node below [`PAIR_MINOR`] is never asked.
pub async fn send_pair_start<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    address: Option<String>,
    relay: Option<String>,
) -> Result<PairStartOutcome> {
    pair_supported(channel)?;
    channel.send(&Message::PairStart { address, relay }).await?;
    match channel.recv().await? {
        Message::PairOffer { link, expires_at } => Ok(PairStartOutcome::Offer { link, expires_at }),
        Message::PairRefused { reason, detail } => Ok(PairStartOutcome::Refused { reason, detail }),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a pairing start",
        )),
    }
}

async fn pair_progress_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<PairProgress> {
    match channel.recv().await? {
        Message::PairProgress(p) => Ok(p),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected where the pairing stands")),
    }
}

/// The desktop that opened the pairing asks where it stands.
pub async fn request_pair_progress<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<PairProgress> {
    pair_supported(channel)?;
    channel.send(&Message::PairStatus).await?;
    pair_progress_answer(channel).await
}

/// The desktop that opened the pairing answers the check numbers it was shown: `attempt` and
/// `numbers` are the ones the Node reported in [`PairProgress::Joining`]. An answer for any
/// other attempt or numbers is ignored by the Node, which returns where the pairing stands.
pub async fn send_pair_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    accepted: bool,
    attempt: &str,
    numbers: &str,
) -> Result<PairProgress> {
    pair_supported(channel)?;
    channel
        .send(&Message::PairAnswer {
            accepted,
            attempt: attempt.to_owned(),
            numbers: numbers.to_owned(),
        })
        .await?;
    pair_progress_answer(channel).await
}

/// The desktop that opened the pairing closes it.
pub async fn send_pair_cancel<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<()> {
    pair_supported(channel)?;
    channel.send(&Message::PairCancel).await?;
    match channel.recv().await? {
        Message::Done => Ok(()),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a pairing cancel",
        )),
    }
}

async fn send_connect<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    request: Message,
) -> Result<ConnectOutcome> {
    connect_supported(channel)?;
    channel.send(&request).await?;
    match channel.recv().await? {
        Message::ConnectApplied {
            server,
            revision,
            warning,
        } => Ok(ConnectOutcome::Applied {
            server,
            revision,
            warning,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(ConnectOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a Connect message",
        )),
    }
}

/// A desktop sends a signed `dn-connect-server v1` to the Node on `channel`. Sent once:
/// nothing is queued or sent again.
pub async fn send_connect_server<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConnectOutcome> {
    send_connect(
        channel,
        Message::ConnectServer {
            message: b64::encode(message),
            signature: b64::encode(signature),
        },
    )
    .await
}

/// A desktop sends a signed `dn-connect-remove v1`, in the same way.
pub async fn send_connect_remove<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConnectOutcome> {
    send_connect(
        channel,
        Message::ConnectRemove {
            message: b64::encode(message),
            signature: b64::encode(signature),
        },
    )
    .await
}

#[cfg(test)]
mod tests;

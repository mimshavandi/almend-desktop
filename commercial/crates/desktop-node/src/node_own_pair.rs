// SPDX-License-Identifier: Elastic-2.0
//! Settings › Devices › Pair a device, on the computer that is the Node: this computer's own
//! Node (running in the app, `crate::node_run`) opens the pairing, and the same dialog the
//! other computers use shows the code, the check numbers and the answer. Nothing is kept
//! here but the open pairing; the code is the Node's.
//!
//! The Node listens only from the first pairing on: starting a pairing starts it, and its
//! address in the link is this computer's address on the local network.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use crate::node_pair::{PairOffer, qr_rows};
use dn_node::control::{PairEvent, PairSession};
use dn_sync::transport::PairProgress;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How long to wait for the Node to answer one step.
const STEP: Duration = Duration::from_secs(10);

/// The pairing this computer's Node has open, if one.
#[derive(Default)]
pub struct Own {
    open: tokio::sync::Mutex<Option<Open>>,
    attempts: AtomicU64,
}

struct Open {
    session: PairSession,
    progress: PairProgress,
}

fn unavailable(message: impl Into<String>) -> IpcError {
    IpcError::new("node_pair_unavailable", message)
}

/// This computer's address on the local network, as the other device reaches it. Asks the
/// system which address leaves for a private network address; nothing is sent.
fn lan_ip() -> Result<IpAddr, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket.connect("10.255.255.255:9").map_err(|e| e.to_string())?;
    let ip = socket.local_addr().map_err(|e| e.to_string())?.ip();
    if ip.is_unspecified() || ip.is_loopback() {
        return Err("no address".into());
    }
    Ok(ip)
}

fn address(port: u16) -> IpcResult<String> {
    let ip = lan_ip().map_err(|_| {
        unavailable(
            "This computer isn't on a network, so another device can't reach it. Connect to \
             your network, then try again.",
        )
    })?;
    Ok(SocketAddr::new(ip, port).to_string())
}

fn apply(own: &Own, progress: &mut PairProgress, event: PairEvent) {
    *progress = match event {
        PairEvent::Offer { expires_at, .. } => PairProgress::Waiting { expires_at },
        PairEvent::Joining {
            name,
            kind,
            numbers,
        } => PairProgress::Joining {
            name,
            kind,
            numbers,
            attempt: own.attempts.fetch_add(1, Ordering::SeqCst).to_string(),
        },
        PairEvent::Paired { name } => PairProgress::Paired { name },
        PairEvent::Ended { reason } if reason.starts_with("Pairing stopped") => {
            PairProgress::Declined
        }
        PairEvent::Ended { reason } => PairProgress::Failed { message: reason },
    };
}

/// Opens a pairing on this computer's Node, starting the Node first if it isn't on. Returns
/// the code. A pairing already open is closed and replaced.
pub async fn start(state: &Arc<AppState>) -> IpcResult<PairOffer> {
    crate::node_run::start(state).await?;
    let dir = state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| unavailable("this app has no data folder"))?;
    let port = dn_node::config::NodeConfig::load(&dir)
        .map_err(unavailable)?
        .listen
        .port();
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    // Closing the old one first frees the Node's one pairing.
    *slot = None;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut session = dn_node::control::pair_session(&dir, address(port)?);
    let first = tokio::time::timeout(STEP, session.events.recv())
        .await
        .map_err(|_| unavailable("The Node didn't answer. Try again."))?;
    match first {
        Some(PairEvent::Offer { link, expires_at }) => {
            let qr = qr_rows(&link).map_err(|e| {
                IpcError::new("node_pair_qr", format!("Couldn't draw the code. {e}"))
            })?;
            *slot = Some(Open {
                session,
                progress: PairProgress::Waiting { expires_at },
            });
            Ok(PairOffer {
                link,
                expires_at,
                qr,
            })
        }
        Some(PairEvent::Ended { reason }) => Err(unavailable(reason)),
        _ => Err(unavailable("The Node couldn't open a pairing. Try again.")),
    }
}

/// Where the pairing stands.
pub async fn progress(state: &Arc<AppState>) -> IpcResult<PairProgress> {
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    let Some(open) = slot.as_mut() else {
        return Ok(PairProgress::None);
    };
    while let Ok(event) = open.session.events.try_recv() {
        apply(own, &mut open.progress, event);
    }
    if let PairProgress::Waiting { expires_at } = open.progress {
        if dn_store::now_ms() / 1000 >= expires_at as i64 {
            open.progress = PairProgress::Expired;
        }
    }
    Ok(open.progress.clone())
}

/// "They match" or "They don't match" for the attempt and numbers the person was shown; any
/// other is ignored.
pub async fn answer(
    state: &Arc<AppState>,
    accepted: bool,
    attempt: &str,
    numbers: &str,
) -> IpcResult<PairProgress> {
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    let Some(open) = slot.as_mut() else {
        return Ok(PairProgress::None);
    };
    let current = matches!(
        &open.progress,
        PairProgress::Joining { attempt: a, numbers: n, .. } if a == attempt && n == numbers
    );
    if !current {
        return Ok(open.progress.clone());
    }
    open.session.answer(accepted).await;
    if !accepted {
        open.progress = PairProgress::Declined;
        return Ok(open.progress.clone());
    }
    // The Node's answer: the device is in, or it failed.
    if let Ok(Some(event)) = tokio::time::timeout(STEP, open.session.events.recv()).await {
        apply(own, &mut open.progress, event);
    }
    Ok(open.progress.clone())
}

/// Closing the dialog: the code stops working.
pub async fn cancel(state: &Arc<AppState>) -> IpcResult<()> {
    *state.node().own_pair.open.lock().await = None;
    Ok(())
}

/// Stops anything open (Delete all, the Node going away).
pub async fn close(state: &AppState) {
    *state.node().own_pair.open.lock().await = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without a Node there is nothing to pair: the refusal says so, and no pairing is open.
    #[tokio::test]
    async fn without_a_node_nothing_opens() {
        let base = std::env::temp_dir().join(format!("op-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        assert!(start(&state).await.is_err());
        assert_eq!(progress(&state).await.unwrap(), PairProgress::None);
        assert_eq!(
            answer(&state, true, "0", "1").await.unwrap(),
            PairProgress::None
        );
        cancel(&state).await.unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Joining shows the numbers; a yes or no for another attempt or other numbers is
    /// ignored; ending with "Pairing stopped" reads as declined, any other as failed.
    #[test]
    fn events_become_the_progress_the_dialog_reads() {
        let own = Own::default();
        let mut progress = PairProgress::None;
        apply(
            &own,
            &mut progress,
            PairEvent::Offer {
                link: "almend://x".into(),
                expires_at: 9,
            },
        );
        assert_eq!(progress, PairProgress::Waiting { expires_at: 9 });
        apply(
            &own,
            &mut progress,
            PairEvent::Ended {
                reason: "Pairing stopped. Nothing was added.".into(),
            },
        );
        assert_eq!(progress, PairProgress::Declined);
        apply(
            &own,
            &mut progress,
            PairEvent::Ended {
                reason: "boom".into(),
            },
        );
        assert_eq!(
            progress,
            PairProgress::Failed {
                message: "boom".into()
            }
        );
    }
}

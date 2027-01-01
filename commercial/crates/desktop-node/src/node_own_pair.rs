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
    /// The person's yes went to the Node for the current attempt; it isn't sent twice.
    answered: Option<String>,
}

fn unavailable(message: impl Into<String>) -> IpcError {
    IpcError::new("node_pair_unavailable", message)
}

/// Addresses a device on the local network could use to reach this computer, from the
/// system's choice of source address for a few private destinations (nothing is sent).
fn lan_candidates() -> Vec<IpAddr> {
    ["192.168.255.255", "10.255.255.255", "172.31.255.255"]
        .into_iter()
        .filter_map(|target| {
            let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
            socket.connect((target, 9)).ok()?;
            Some(socket.local_addr().ok()?.ip())
        })
        .collect()
}

/// The first private (RFC 1918) address of the candidates. A tunnel's or a public address
/// is never put in a pairing link: the Node answers the local network only.
fn pick_lan(candidates: impl IntoIterator<Item = IpAddr>) -> Option<IpAddr> {
    candidates.into_iter().find(|ip| match ip {
        IpAddr::V4(v4) => v4.is_private() && dn_node::config::is_local_network(*ip),
        IpAddr::V6(_) => false,
    })
}

fn address(port: u16) -> IpcResult<String> {
    let ip = pick_lan(lan_candidates()).ok_or_else(|| {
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
        PairEvent::Declined => PairProgress::Declined,
        PairEvent::Busy => PairProgress::Failed {
            message: dn_node::control::PAIRING_OPEN.into(),
        },
        PairEvent::Ended { reason } => PairProgress::Failed { message: reason },
    };
}

/// Opens a pairing on this computer's Node, starting the Node first if it isn't on. Returns
/// the code. A pairing already open is closed and replaced.
///
/// The Node listens only while a pairing is open, unless a device is paired: once this has
/// started it, every way out that doesn't leave a pairing open ends it, which stops a Node
/// nobody is paired with. The one exception is a pairing that something else holds open (a
/// terminal's `dn node pair`): the Node is that pairing's, and stopping it would cut it off.
pub async fn start(state: &Arc<AppState>) -> IpcResult<PairOffer> {
    // One pairing step at a time: the lock is held from starting the Node until the code is
    // out, and by every end path while it stops the Node, so an old close can't stop the
    // Node under a new pairing.
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    crate::node_run::start(state).await?;
    match open(state, &mut slot).await {
        Ok(offer) => Ok(offer),
        Err(Refused {
            error,
            held_elsewhere,
        }) => {
            if !held_elsewhere {
                end(state, &mut slot).await;
            }
            Err(error)
        }
    }
}

/// Why opening a pairing failed, and whether something else holds the Node's one pairing.
struct Refused {
    error: IpcError,
    held_elsewhere: bool,
}

impl From<IpcError> for Refused {
    fn from(error: IpcError) -> Self {
        Refused {
            error,
            held_elsewhere: false,
        }
    }
}

/// The part of [`start`] after the Node is on. The caller holds the lock and ends the
/// pairing when this fails.
async fn open(state: &Arc<AppState>, slot: &mut Option<Open>) -> Result<PairOffer, Refused> {
    let dir = state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| unavailable("this app has no data folder"))?;
    let port = dn_node::config::NodeConfig::load(&dir)
        .map_err(unavailable)?
        .listen
        .port();
    // Closing the old one first frees the Node's one pairing.
    *slot = None;
    let address = address(port)?;
    open_with(slot, &dir, address).await
}

/// Asks the Node in `dir` for a code. The Node may take a moment to notice that the old
/// pairing is closed, so a refusal for an open pairing is tried again a few times.
async fn open_with(
    slot: &mut Option<Open>,
    dir: &std::path::Path,
    address: String,
) -> Result<PairOffer, Refused> {
    let mut tries = 0;
    let (session, first) = loop {
        let mut session = dn_node::control::pair_session(dir, address.clone());
        let first = tokio::time::timeout(STEP, session.events.recv())
            .await
            .map_err(|_| unavailable("The Node didn't answer. Try again."))?;
        tries += 1;
        if !matches!(first, Some(PairEvent::Busy)) || tries >= 10 {
            break (session, first);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    match first {
        Some(PairEvent::Offer { link, expires_at }) => {
            let qr = qr_rows(&link).map_err(|e| {
                IpcError::new("node_pair_qr", format!("Couldn't draw the code. {e}"))
            })?;
            *slot = Some(Open {
                session,
                progress: PairProgress::Waiting { expires_at },
                answered: None,
            });
            Ok(PairOffer {
                link,
                expires_at,
                qr,
            })
        }
        // Still open after the tries: something else (a terminal's `dn node pair`) holds the
        // Node's pairing, so the Node is left as it is.
        Some(PairEvent::Busy) => Err(Refused {
            error: unavailable(dn_node::control::PAIRING_OPEN),
            held_elsewhere: true,
        }),
        Some(PairEvent::Ended { reason }) => Err(unavailable(reason).into()),
        Some(PairEvent::Declined) => {
            Err(unavailable("The Node stopped the pairing. Try again.").into())
        }
        Some(PairEvent::Joining { .. } | PairEvent::Paired { .. }) | None => {
            Err(unavailable("The Node couldn't open a pairing. Try again.").into())
        }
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
    if let PairProgress::Waiting { expires_at } = open.progress
        && dn_store::now_ms() / 1000 >= expires_at as i64
    {
        open.progress = PairProgress::Expired;
    }
    let now = open.progress.clone();
    let over = matches!(
        now,
        PairProgress::Expired | PairProgress::Declined | PairProgress::Failed { .. }
    );
    if over {
        end(state, &mut slot).await;
    }
    Ok(now)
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
    if !accepted {
        open.session.answer(false).await;
        open.progress = PairProgress::Declined;
        end(state, &mut slot).await;
        return Ok(PairProgress::Declined);
    }
    if open.answered.as_deref() != Some(attempt) {
        open.session.answer(true).await;
        open.answered = Some(attempt.to_owned());
    }
    // The Node's answer: the device is in, or it failed. A slow Node is still adding the
    // device: it stays Joining, and the dialog asks again (progress) or closes (cancel).
    // Only a real end stops anything, so the Node is never cut off in the middle of the add.
    if let Ok(Some(event)) = tokio::time::timeout(STEP, open.session.events.recv()).await {
        apply(own, &mut open.progress, event);
    }
    let now = open.progress.clone();
    if matches!(
        now,
        PairProgress::Failed { .. } | PairProgress::Declined | PairProgress::Expired
    ) {
        end(state, &mut slot).await;
    }
    Ok(now)
}

/// Closing the dialog: the code stops working.
///
/// The one exception is a device being added right now: the person said the numbers match and
/// the Node hasn't said it's done. Ending then would stop the Node in the middle of the add
/// (a device listed but not in the group), so the Node gets a moment to finish, and if it
/// still hasn't, it is left as it is, with the pairing it is finishing. The next pairing or
/// the next end stops it, as it would any Node nobody is paired with.
pub async fn cancel(state: &Arc<AppState>) -> IpcResult<()> {
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    if let Settled::Adding = settle(own, &mut slot, STEP).await {
        return Ok(());
    }
    end(state, &mut slot).await;
    Ok(())
}

/// Where a pairing being closed stands.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    /// Nothing is in the middle of being added: it can be ended.
    Done,
    /// A device the person accepted is still being added after `wait`: leave it.
    Adding,
}

/// Gives an accepted device up to `wait` to finish being added before the pairing is closed.
async fn settle(own: &Own, slot: &mut Option<Open>, wait: Duration) -> Settled {
    let adding = |open: &Open| {
        matches!(
            &open.progress,
            PairProgress::Joining { attempt, .. } if open.answered.as_deref() == Some(attempt)
        )
    };
    let Some(open) = slot.as_mut() else {
        return Settled::Done;
    };
    if adding(open)
        && let Ok(Some(event)) = tokio::time::timeout(wait, open.session.events.recv()).await
    {
        apply(own, &mut open.progress, event);
    }
    if adding(open) {
        Settled::Adding
    } else {
        Settled::Done
    }
}

/// Ends the pairing in `slot`, and stops the Node when no device is paired with it: a Node
/// nobody is paired with listens only while a pairing is open (the Network row says so).
/// The caller holds the lock, so a pairing opened right after can't have its Node stopped
/// by this one.
async fn end(state: &Arc<AppState>, slot: &mut Option<Open>) {
    *slot = None;
    let Some(dir) = state.data_dir().map(|d| d.join("node")) else {
        return;
    };
    state.node().run.stop_unless_paired(&dir).await;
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
        // Best effort, after the state lets go of its database: Windows won't delete an open file.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Joining shows the numbers; a yes or no for another attempt or other numbers is
    /// ignored; a declined pairing reads as declined, any other end as failed.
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
        apply(&own, &mut progress, PairEvent::Declined);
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

    /// A fake Node: answers every connection to its control socket with `reply`, a line of
    /// the control protocol (or closes it at once when none).
    #[cfg(unix)]
    async fn fake_node(dir: &std::path::Path, reply: Option<&'static str>) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        std::fs::create_dir_all(dir).unwrap();
        let listener =
            tokio::net::UnixListener::bind(dir.join(dn_node::control::SOCKET_FILE)).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut line = String::new();
                    let _ = BufReader::new(read).read_line(&mut line).await;
                    if let Some(reply) = reply {
                        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                        // Keep it open so the session ends on the reply, not on a close.
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                });
            }
        });
    }

    /// A fake Node for a pairing in its last step: after `after` it sends `line` on the first
    /// connection (nothing when none) and keeps the connection open.
    #[cfg(unix)]
    async fn slow_node(dir: &std::path::Path, after: Duration, line: Option<&'static str>) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        std::fs::create_dir_all(dir).unwrap();
        let listener =
            tokio::net::UnixListener::bind(dir.join(dn_node::control::SOCKET_FILE)).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut request = String::new();
                    let _ = BufReader::new(read).read_line(&mut request).await;
                    tokio::time::sleep(after).await;
                    if let Some(line) = line {
                        let _ = write.write_all(format!("{line}\n").as_bytes()).await;
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                });
            }
        });
    }

    /// A pairing open on `dir`'s fake Node, the numbers shown and (when `answered`) the person's
    /// yes sent.
    #[cfg(unix)]
    fn joining(dir: &std::path::Path, answered: bool) -> Option<Open> {
        Some(Open {
            session: dn_node::control::pair_session(dir, "192.168.1.2:7443".into()),
            progress: PairProgress::Joining {
                name: "Phone".into(),
                kind: "phone".into(),
                numbers: "12 34".into(),
                attempt: "0".into(),
            },
            answered: answered.then(|| "0".to_owned()),
        })
    }

    /// Closing the dialog while an accepted device is still being added doesn't end the
    /// pairing (which would stop the Node mid-add); the Node's end is waited for first, and
    /// a device not yet accepted, or a pairing not joining, ends at once.
    #[cfg(unix)]
    #[tokio::test]
    async fn closing_while_a_device_is_being_added_waits_for_the_end() {
        let own = Own::default();
        let quick = Duration::from_millis(200);

        // Accepted, and the Node is slow: still adding after the wait, so it is left alone.
        let base = short_folder("add1");
        let dir = base.join("node");
        slow_node(&dir, Duration::from_secs(60), None).await;
        let mut slot = joining(&dir, true);
        assert_eq!(settle(&own, &mut slot, quick).await, Settled::Adding);
        assert!(slot.is_some(), "the Node's pairing is kept");
        let _ = std::fs::remove_dir_all(&base);

        // Accepted, and the Node finishes within the wait: it is over, and can be ended.
        let base = short_folder("add2");
        let dir = base.join("node");
        slow_node(
            &dir,
            Duration::from_millis(50),
            Some(r#"{"type":"paired","name":"Phone"}"#),
        )
        .await;
        let mut slot = joining(&dir, true);
        assert_eq!(
            settle(&own, &mut slot, Duration::from_secs(5)).await,
            Settled::Done
        );
        assert_eq!(
            slot.as_ref().unwrap().progress,
            PairProgress::Paired {
                name: "Phone".into()
            }
        );
        let _ = std::fs::remove_dir_all(&base);

        // Not accepted yet: nothing is being added, so it ends at once.
        let base = short_folder("add3");
        let dir = base.join("node");
        slow_node(&dir, Duration::from_secs(60), None).await;
        let mut slot = joining(&dir, false);
        assert_eq!(settle(&own, &mut slot, quick).await, Settled::Done);
        // Nothing open.
        assert_eq!(settle(&own, &mut None, quick).await, Settled::Done);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    fn short_folder(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("op-{tag}-{}", std::process::id()))
    }

    /// After the Node is on, a pairing that can't be opened ends it (which stops a Node nobody
    /// is paired with), whatever the reason: the Node's own refusal (the licence), a pairing
    /// it declined, or a Node that closes on the session. Only a pairing something else holds
    /// open is left alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_pairing_that_cant_open_ends_unless_something_else_holds_it() {
        for (tag, reply, held_elsewhere) in [
            (
                "lic",
                Some(
                    r#"{"type":"error","message":"This Node can't pair devices: the Node's licence ended."}"#,
                ),
                false,
            ),
            ("dec", Some(r#"{"type":"declined"}"#), false),
            ("close", None, false),
            ("busy", Some(r#"{"type":"pairing_open"}"#), true),
        ] {
            let base = short_folder(tag);
            let dir = base.join("node");
            fake_node(&dir, reply).await;
            let mut slot = None;
            let Err(refused) = open_with(&mut slot, &dir, "192.168.1.2:7443".into()).await else {
                panic!("{tag}: no pairing should open");
            };
            assert_eq!(refused.held_elsewhere, held_elsewhere, "{tag}");
            assert!(slot.is_none(), "{tag}");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Only a private (RFC 1918) address goes in a link: not a tunnel's carrier-grade or a
    /// public one, not loopback, link-local or IPv6.
    #[test]
    fn only_a_private_address_goes_in_the_link() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(pick_lan([ip("192.168.1.20")]), Some(ip("192.168.1.20")));
        assert_eq!(
            pick_lan([
                ip("100.64.0.9"),
                ip("203.0.113.5"),
                ip("127.0.0.1"),
                ip("169.254.1.1"),
                ip("fd00::1"),
                ip("172.20.0.4")
            ]),
            Some(ip("172.20.0.4"))
        );
        assert_eq!(pick_lan([ip("203.0.113.5"), ip("100.64.0.9")]), None);
        assert_eq!(pick_lan([]), None);
    }
}

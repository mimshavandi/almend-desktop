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
    /// How many times a pairing has been ended (and the Node stopped unless paired).
    #[cfg(test)]
    ends: AtomicU64,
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
/// the Node hasn't reported that it's done. Ending then would stop the Node in the middle of
/// the add (a device listed but not in the group), so that pairing is handed to a task that
/// gives the Node up to [`STEP`] to finish and only then ends it. The dialog isn't held up,
/// and neither is anything else waiting for the pairing.
pub async fn cancel(state: &Arc<AppState>) -> IpcResult<()> {
    cancel_within(state, STEP).await;
    Ok(())
}

/// How closing the dialog went.
#[derive(Debug, PartialEq, Eq)]
enum Closed {
    /// The pairing is over, and the Node is stopped unless a device is paired.
    Ended,
    /// A device is still being added: a task ends the pairing once the Node is done, or
    /// after `wait`.
    Finishing,
}

async fn cancel_within(state: &Arc<AppState>, wait: Duration) -> Closed {
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    if let Some(open) = slot.as_mut() {
        // What the Node has already said counts: it may have ended the add.
        while let Ok(event) = open.session.events.try_recv() {
            apply(own, &mut open.progress, event);
        }
        if adding(open)
            && let Some(open) = slot.take()
        {
            drop(slot);
            tracing::info!(
                "closing the pairing dialog while a device is being added; the Node finishes first"
            );
            tokio::spawn(finish(state.clone(), open, wait));
            return Closed::Finishing;
        }
    }
    end(state, &mut slot).await;
    Closed::Ended
}

/// The person accepted the numbers for the current attempt, and the Node hasn't said it's over.
fn adding(open: &Open) -> bool {
    matches!(
        &open.progress,
        PairProgress::Joining { attempt, .. } if open.answered.as_deref() == Some(attempt)
    )
}

/// Waits for the Node to finish adding the device (up to `wait`; a Node that went away ends
/// it sooner), then ends the pairing, unless a new one was opened in the meantime: that one
/// is the Node's now.
async fn finish(state: Arc<AppState>, mut open: Open, wait: Duration) {
    let own = &state.node().own_pair;
    let deadline = tokio::time::Instant::now() + wait;
    while adding(&open) {
        match tokio::time::timeout_at(deadline, open.session.events.recv()).await {
            Ok(Some(event)) => apply(own, &mut open.progress, event),
            // The Node closed the session, or it took too long.
            Ok(None) | Err(_) => break,
        }
    }
    let mut slot = own.open.lock().await;
    if slot.is_none() {
        end(&state, &mut slot).await;
    }
}

/// Ends the pairing in `slot`, and stops the Node when no device is paired with it: a Node
/// nobody is paired with listens only while a pairing is open (the Network row says so).
/// The caller holds the lock, so a pairing opened right after can't have its Node stopped
/// by this one.
async fn end(state: &Arc<AppState>, slot: &mut Option<Open>) {
    #[cfg(test)]
    state.node().own_pair.ends.fetch_add(1, Ordering::SeqCst);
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

    /// A fake Node that, on every connection, sends `lines` after `after` and then keeps the
    /// connection open for `keep` (so it closes the session when that is zero).
    #[cfg(unix)]
    async fn scripted_node(
        dir: &std::path::Path,
        after: Duration,
        lines: Vec<&'static str>,
        keep: Duration,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        std::fs::create_dir_all(dir).unwrap();
        let listener =
            tokio::net::UnixListener::bind(dir.join(dn_node::control::SOCKET_FILE)).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let lines = lines.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut request = String::new();
                    let _ = BufReader::new(read).read_line(&mut request).await;
                    tokio::time::sleep(after).await;
                    for line in lines {
                        let _ = write.write_all(format!("{line}\n").as_bytes()).await;
                    }
                    tokio::time::sleep(keep).await;
                });
            }
        });
    }

    /// An app state with a pairing open on `dir`'s fake Node, the numbers shown (attempt "0")
    /// and, when `answered`, the person's yes sent.
    #[cfg(unix)]
    async fn state_joining(dir: &std::path::Path, answered: bool) -> Arc<AppState> {
        let state = crate::test_host::in_memory();
        *state.node().own_pair.open.lock().await = Some(Open {
            session: dn_node::control::pair_session(dir, "192.168.1.2:7443".into()),
            progress: PairProgress::Joining {
                name: "Phone".into(),
                kind: "phone".into(),
                numbers: "12 34".into(),
                attempt: "0".into(),
            },
            answered: answered.then(|| "0".to_owned()),
        });
        state
    }

    /// Waits until the pairing has been ended `n` times, or fails after `within`.
    #[cfg(unix)]
    async fn ended(state: &Arc<AppState>, n: u64, within: Duration) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < within {
            if state.node().own_pair.ends.load(Ordering::SeqCst) >= n {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[cfg(unix)]
    fn ends(state: &Arc<AppState>) -> u64 {
        state.node().own_pair.ends.load(Ordering::SeqCst)
    }

    /// Closing while a device the person accepted is being added hands the pairing to a task
    /// and returns at once; the task ends it when the Node is done, when it goes away, or
    /// after the wait. Any other close ends at once.
    #[cfg(unix)]
    #[tokio::test]
    async fn closing_while_a_device_is_being_added_lets_the_node_finish() {
        let quick = Duration::from_millis(400);
        let at = std::time::Instant::now;

        // Not accepted yet: nothing is being added, so it ends at once.
        let base = short_folder("add1");
        let dir = base.join("node");
        scripted_node(&dir, Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&dir, false).await;
        let t = at();
        assert_eq!(cancel_within(&state, quick).await, Closed::Ended);
        assert!(t.elapsed() < Duration::from_millis(300));
        assert_eq!(ends(&state), 1);
        drop(state);
        let _ = std::fs::remove_dir_all(&base);

        // Nothing open: ends at once.
        let state = crate::test_host::in_memory();
        assert_eq!(cancel_within(&state, quick).await, Closed::Ended);
        assert_eq!(ends(&state), 1);

        // Accepted and the Node is slow: closing returns at once without ending; the task
        // ends it after the wait, not before.
        let base = short_folder("add2");
        let dir = base.join("node");
        scripted_node(&dir, Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&dir, true).await;
        let t = at();
        assert_eq!(cancel_within(&state, quick).await, Closed::Finishing);
        assert!(t.elapsed() < Duration::from_millis(300), "closing waited");
        assert!(state.node().own_pair.open.lock().await.is_none());
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(ends(&state), 0, "ended before the wait was over");
        assert!(ended(&state, 1, Duration::from_secs(3)).await);
        assert!(t.elapsed() >= quick, "ended before the wait was over");
        drop(state);
        let _ = std::fs::remove_dir_all(&base);

        // Accepted and the Node finishes within the wait: ended then, not at the deadline.
        let base = short_folder("add3");
        let dir = base.join("node");
        scripted_node(
            &dir,
            Duration::from_millis(100),
            vec![r#"{"type":"paired","name":"Phone"}"#],
            Duration::from_secs(5),
        )
        .await;
        let state = state_joining(&dir, true).await;
        let t = at();
        assert_eq!(
            cancel_within(&state, Duration::from_secs(8)).await,
            Closed::Finishing
        );
        assert!(ended(&state, 1, Duration::from_secs(4)).await);
        assert!(t.elapsed() < Duration::from_secs(4));
        drop(state);
        let _ = std::fs::remove_dir_all(&base);

        // Accepted and the Node closes the session: ended then, not at the deadline.
        let base = short_folder("add4");
        let dir = base.join("node");
        scripted_node(&dir, Duration::from_millis(100), vec![], Duration::ZERO).await;
        let state = state_joining(&dir, true).await;
        let t = at();
        assert_eq!(
            cancel_within(&state, Duration::from_secs(8)).await,
            Closed::Finishing
        );
        assert!(ended(&state, 1, Duration::from_secs(4)).await);
        assert!(t.elapsed() < Duration::from_secs(4));
        drop(state);
        let _ = std::fs::remove_dir_all(&base);

        // Several events already queued: the later ones count, not just the first, so the
        // add that the Node has already finished ends at once.
        let base = short_folder("add5");
        let dir = base.join("node");
        scripted_node(
            &dir,
            Duration::ZERO,
            vec![
                r#"{"type":"joining","name":"Tablet","kind":"tablet","numbers":"56 78"}"#,
                r#"{"type":"paired","name":"Tablet"}"#,
            ],
            Duration::from_secs(5),
        )
        .await;
        let state = state_joining(&dir, true).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(cancel_within(&state, quick).await, Closed::Ended);
        assert_eq!(ends(&state), 1);
        drop(state);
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

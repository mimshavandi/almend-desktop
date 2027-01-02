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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// How long to wait for the Node to answer one step.
const STEP: Duration = Duration::from_secs(10);

/// How long a closed pairing waits for a device being added to finish. The Node puts no limit
/// on that step once the person has said yes (it is a few messages to a device on the local
/// network), so this only bounds a device that has gone silent: past it the Node is left
/// running, never stopped in the middle of the add, and the next pairing to end stops it.
const ADD_CAP: Duration = Duration::from_secs(5 * 60);

/// The pairing this computer's Node has open, if one.
#[derive(Default)]
pub struct Own {
    open: tokio::sync::Mutex<Option<Open>>,
    attempts: AtomicU64,
    /// The task finishing a closed pairing whose device was still being added.
    finishing: std::sync::Mutex<Option<Finishing>>,
    /// How many times a pairing has been ended, and how many of those asked the Node to stop
    /// (unless a device is paired).
    #[cfg(test)]
    ends: AtomicU64,
    #[cfg(test)]
    stops: AtomicU64,
}

/// A task waiting for a closed pairing's device to finish being added.
struct Finishing {
    task: tokio::task::JoinHandle<()>,
    /// The add is still going on (the task has seen neither its end nor the session close).
    adding: Arc<AtomicBool>,
}

impl Own {
    /// Abandons the task finishing a closed pairing, if one: its device's add carries on in
    /// the Node, which this no longer waits for. Whether it was still waiting.
    fn abandon_finishing(&self) -> bool {
        let finishing = self
            .finishing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        finishing.is_some_and(|f| {
            let pending = !f.task.is_finished();
            f.task.abort();
            pending
        })
    }

    /// Forgets the task whose flag is `adding`, as it exits.
    fn forget_finishing(&self, adding: &Arc<AtomicBool>) {
        let mut slot = self.finishing.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|f| Arc::ptr_eq(&f.adding, adding))
        {
            *slot = None;
        }
    }

    /// A closed pairing's device is really still being added.
    fn add_in_progress(&self) -> bool {
        self.finishing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|f| !f.task.is_finished() && f.adding.load(Ordering::SeqCst))
    }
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
        PairEvent::Full(full) => full.progress(),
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
    // A device the last pairing accepted may still be being added; its task is left alone
    // until this one has its code, so that if this fails the task still ends the pairing.
    let adding_before = own.add_in_progress();
    crate::node_run::start(state).await?;
    let opened = open(state, &mut slot).await;
    settle_open(state, &mut slot, opened, adding_before).await
}

/// The end of [`start`]: a code opened takes over from a task finishing the last pairing (the
/// add carries on in the Node); a refusal ends the pairing, except where something else holds
/// the Node's pairing or a device is still being added (the Node is that one's, and its task
/// ends the pairing when it is done).
async fn settle_open(
    state: &Arc<AppState>,
    slot: &mut Option<Open>,
    opened: Result<PairOffer, Refused>,
    adding_before: bool,
) -> IpcResult<PairOffer> {
    match opened {
        Ok(offer) => {
            state.node().own_pair.abandon_finishing();
            Ok(offer)
        }
        Err(Refused {
            mut error,
            held_elsewhere,
        }) => {
            if held_elsewhere && adding_before {
                error = unavailable("The last device is still being added. Try again in a moment.");
            }
            if !held_elsewhere && !adding_before {
                end(state, slot).await;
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
        // Nothing the licence allows fits, so there's no code to show.
        Some(PairEvent::Full(full)) => Err(IpcError::new("node_pair_full", full.message()).into()),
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
        PairProgress::Expired
            | PairProgress::Declined
            | PairProgress::Failed { .. }
            | PairProgress::Full { .. }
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
        PairProgress::Failed { .. }
            | PairProgress::Declined
            | PairProgress::Expired
            | PairProgress::Full { .. }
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
/// waits for the Node to finish (see [`ADD_CAP`]) and only then ends it. The dialog isn't
/// held up, and neither is anything else waiting for the pairing. A new pairing, Delete all
/// and the app closing abandon that task; the add carries on in the Node.
pub async fn cancel(state: &Arc<AppState>) -> IpcResult<()> {
    cancel_within(state, ADD_CAP).await;
    Ok(())
}

/// How closing the dialog went.
#[derive(Debug, PartialEq, Eq)]
enum Closed {
    /// The pairing is over, and the Node is stopped unless a device is paired.
    Ended,
    /// A device is still being added: a task ends the pairing once the Node is done (or
    /// leaves the Node running after `wait`).
    Finishing,
}

async fn cancel_within(state: &Arc<AppState>, wait: Duration) -> Closed {
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    if slot.is_none() && own.add_in_progress() {
        // The pairing was closed already and its device is still being added (the dialog
        // was closed again, say after a refused new code): ending it now would stop the
        // Node mid-add. The task ends it when the add is over.
        return Closed::Finishing;
    }
    if let Some(open) = slot.as_mut() {
        // What the Node has already said counts: it may have ended the add.
        while let Ok(event) = open.session.events.try_recv() {
            apply(own, &mut open.progress, event);
        }
        if adding(open)
            && let Some(open) = slot.take()
        {
            drop(slot);
            tracing::info!("pairing closed while a device is being added; waiting for the Node");
            let adding = Arc::new(AtomicBool::new(true));
            let task = tokio::spawn(finish(state.clone(), open, wait, adding.clone()));
            let old = own
                .finishing
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(Finishing { task, adding });
            if let Some(old) = old {
                old.task.abort();
            }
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

/// Waits for the Node to finish adding the device, then ends the pairing (which stops a Node
/// nobody is paired with), unless a new one was opened in the meantime: that one is the
/// Node's now. Never cuts the Node off mid-add: if the add hasn't finished after `wait`
/// (the device went silent), the Node is left running for the next pairing's end to stop.
async fn finish(
    state: Arc<AppState>,
    mut open: Open,
    wait: Duration,
    in_progress: Arc<AtomicBool>,
) {
    /// Forgets the task when it exits, however it does.
    struct Forget<'a>(&'a Own, Arc<AtomicBool>);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            self.0.forget_finishing(&self.1);
        }
    }
    let own = &state.node().own_pair;
    let _forget = Forget(own, in_progress.clone());
    let deadline = tokio::time::Instant::now() + wait;
    while adding(&open) {
        match tokio::time::timeout_at(deadline, open.session.events.recv()).await {
            Ok(Some(event)) => apply(own, &mut open.progress, event),
            Ok(None) => {
                tracing::info!("the Node closed the pairing session; ending the pairing");
                break;
            }
            Err(_) => {
                in_progress.store(false, Ordering::SeqCst);
                tracing::warn!(
                    "a device was still being added after {wait:?}; the Node is left running"
                );
                return;
            }
        }
    }
    // Over (or the Node is gone): only ending the pairing is left.
    in_progress.store(false, Ordering::SeqCst);
    let mut slot = own.open.lock().await;
    if slot.is_none() {
        tracing::info!("the device's add is over; ending the pairing");
        end(&state, &mut slot).await;
    } else {
        tracing::info!("a new pairing is open; leaving the Node to it");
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
    #[cfg(test)]
    state.node().own_pair.stops.fetch_add(1, Ordering::SeqCst);
    state.node().run.stop_unless_paired(&dir).await;
}

/// Stops anything open (Delete all, the Node going away).
pub async fn close(state: &AppState) {
    // The lock first, as `start` takes it: a task that is in the middle of ending a pairing
    // (stopping the Node) holds it, so it is never abandoned half-way; then nothing it could
    // end is left.
    let own = &state.node().own_pair;
    let mut slot = own.open.lock().await;
    own.abandon_finishing();
    *slot = None;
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

    /// The pairing the test state has open on `dir`'s fake Node: the numbers shown (attempt
    /// "0") and, when `answered`, the person's yes sent.
    #[cfg(unix)]
    fn joining(dir: &std::path::Path, answered: bool) -> Open {
        Open {
            session: dn_node::control::pair_session(dir, "192.168.1.2:7443".into()),
            progress: PairProgress::Joining {
                name: "Phone".into(),
                kind: "phone".into(),
                numbers: "12 34".into(),
                attempt: "0".into(),
            },
            answered: answered.then(|| "0".to_owned()),
        }
    }

    /// An app state (its data folder `base`) with a pairing open on `base/node`'s fake Node.
    #[cfg(unix)]
    async fn state_joining(base: &std::path::Path, answered: bool) -> Arc<AppState> {
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        *state.node().own_pair.open.lock().await = Some(joining(&base.join("node"), answered));
        state
    }

    #[cfg(unix)]
    fn counts(state: &Arc<AppState>) -> (u64, u64) {
        let own = &state.node().own_pair;
        (
            own.ends.load(Ordering::SeqCst),
            own.stops.load(Ordering::SeqCst),
        )
    }

    /// Waits until the pairing has been ended once, or fails after `within`.
    #[cfg(unix)]
    async fn ended(state: &Arc<AppState>, within: Duration) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < within {
            if counts(state).0 >= 1 {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    /// A folder with a fake Node in `node`.
    #[cfg(unix)]
    async fn with_node(
        tag: &str,
        after: Duration,
        lines: Vec<&'static str>,
        keep: Duration,
    ) -> std::path::PathBuf {
        let base = short_folder(tag);
        scripted_node(&base.join("node"), after, lines, keep).await;
        base
    }

    const PAIRED: &str = r#"{"type":"paired","name":"Phone"}"#;

    /// Not accepted yet, or nothing open: nothing is being added, so closing ends the pairing
    /// and asks the Node to stop (unless a device is paired) at once.
    #[cfg(unix)]
    #[tokio::test]
    async fn closing_when_nothing_is_being_added_ends_the_pairing() {
        let base = with_node("c1", Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&base, false).await;
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Ended);
        assert_eq!(counts(&state), (1, 1));
        assert!(state.node().own_pair.open.lock().await.is_none());

        let state2 = crate::test_host::open_for_tests(&base.join("app2.db"));
        assert_eq!(cancel_within(&state2, ADD_CAP).await, Closed::Ended);
        assert_eq!(counts(&state2), (1, 1));
        drop((state, state2));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An accepted device still being added: closing returns with the pairing not ended (the
    /// Node isn't stopped mid-add). A Node that never finishes is left running when the cap
    /// is up: logged, nothing ended, nothing stopped.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_device_that_never_finishes_leaves_the_node_running() {
        let base = with_node("c2", Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&base, true).await;
        let cap = Duration::from_millis(600);
        assert_eq!(cancel_within(&state, cap).await, Closed::Finishing);
        assert!(state.node().own_pair.open.lock().await.is_none());
        assert_eq!(counts(&state), (0, 0));
        let handle = state
            .node()
            .own_pair
            .finishing
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .task;
        tokio::time::timeout(Duration::from_secs(20), handle)
            .await
            .expect("the task ends at the cap")
            .unwrap();
        assert_eq!(counts(&state), (0, 0), "the Node was stopped mid-add");
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The Node finishes the add, or goes away: only then is the pairing ended and the Node
    /// stopped (unless a device is paired).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_pairing_ends_when_the_node_is_done_or_gone() {
        let done = Duration::from_millis(150);
        for (tag, lines, keep) in [
            ("c3", vec![PAIRED], Duration::from_secs(5)),
            (
                "c4",
                vec![r#"{"type":"error","message":"couldn't add the device"}"#],
                Duration::from_secs(5),
            ),
            ("c5", vec![], Duration::ZERO),
        ] {
            let base = with_node(tag, done, lines, keep).await;
            let state = state_joining(&base, true).await;
            assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
            assert_eq!(counts(&state), (0, 0), "{tag}: ended at once");
            assert!(ended(&state, Duration::from_secs(20)).await, "{tag}");
            assert_eq!(counts(&state), (1, 1), "{tag}");
            // The task forgets itself as it exits.
            let start = std::time::Instant::now();
            while state.node().own_pair.finishing.lock().unwrap().is_some()
                && start.elapsed() < Duration::from_secs(20)
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(
                state.node().own_pair.finishing.lock().unwrap().is_none(),
                "{tag}: a finished task was left in place"
            );
            drop(state);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Everything the Node already said counts, not just the first event.
    #[cfg(unix)]
    #[tokio::test]
    async fn events_already_queued_are_all_read_before_deciding() {
        let base = with_node(
            "c6",
            Duration::ZERO,
            vec![
                r#"{"type":"joining","name":"Tablet","kind":"tablet","numbers":"56 78"}"#,
                PAIRED,
            ],
            Duration::from_secs(5),
        )
        .await;
        let state = state_joining(&base, true).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Ended);
        assert_eq!(counts(&state), (1, 1));
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A pairing opened while the task waits is the Node's now: when the add is over the task
    /// neither ends it nor stops the Node.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_pairing_opened_meanwhile_is_left_alone() {
        let base = with_node(
            "c7",
            Duration::from_millis(100),
            vec![PAIRED],
            Duration::from_secs(5),
        )
        .await;
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        let other = with_node("c7b", Duration::from_secs(60), vec![], Duration::ZERO).await;
        *state.node().own_pair.open.lock().await = Some(joining(&other.join("node"), false));
        finish(
            state.clone(),
            joining(&base.join("node"), true),
            ADD_CAP,
            Arc::new(AtomicBool::new(true)),
        )
        .await;
        assert_eq!(counts(&state), (0, 0));
        assert!(state.node().own_pair.open.lock().await.is_some());
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&other);
    }

    /// A new pairing, and Delete all, abandon the task: it doesn't end anything afterwards.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_pairing_or_delete_all_abandons_the_task() {
        for via_close in [false, true] {
            let tag = if via_close { "c8" } else { "c9" };
            // The Node would finish in half a second; the task is abandoned before that.
            let base = with_node(
                tag,
                Duration::from_millis(500),
                vec![PAIRED],
                Duration::from_secs(5),
            )
            .await;
            let state = state_joining(&base, true).await;
            assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
            if via_close {
                close(&state).await;
            } else {
                assert!(state.node().own_pair.abandon_finishing(), "pending");
            }
            assert!(state.node().own_pair.finishing.lock().unwrap().is_none());
            assert!(!state.node().own_pair.abandon_finishing());
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert_eq!(counts(&state), (0, 0), "{tag}: the abandoned task ended it");
            drop(state);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    fn refused(held_elsewhere: bool) -> Result<PairOffer, Refused> {
        Err(Refused {
            error: unavailable(dn_node::control::PAIRING_OPEN),
            held_elsewhere,
        })
    }

    /// A refused code after a device was accepted: while its add is really going on, the
    /// refusal says so and the Node is left to it; once the add is over (or nothing was being
    /// added) it is the plain refusal. Only a refusal nothing else explains ends the pairing.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_refusal_while_the_last_device_is_added_says_so() {
        let base = with_node("d1", Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&base, true).await;
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
        let own = &state.node().own_pair;
        assert!(own.add_in_progress());
        let mut slot = None;

        // Busy with the add: the sentence, the Node left alone, the task kept for later.
        let err = settle_open(&state, &mut slot, refused(true), true)
            .await
            .unwrap_err();
        assert_eq!(
            err.message,
            "The last device is still being added. Try again in a moment."
        );
        // Some other refusal while the add goes on: still not ended here.
        assert!(
            settle_open(&state, &mut slot, refused(false), true)
                .await
                .is_err()
        );
        assert_eq!(counts(&state), (0, 0));
        assert!(own.add_in_progress(), "the task is still waiting");

        // The dialog is closed again meanwhile: the pairing is already closed and the add is
        // still going on, so nothing is ended and the Node isn't stopped.
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
        assert_eq!(counts(&state), (0, 0));
        assert!(own.add_in_progress());

        // Nothing being added and a terminal's pairing holds the Node: the plain refusal.
        let err = settle_open(&state, &mut slot, refused(true), false)
            .await
            .unwrap_err();
        assert_eq!(err.message, dn_node::control::PAIRING_OPEN);
        assert_eq!(counts(&state), (0, 0));
        // Nothing being added and any other refusal: the pairing ends.
        assert!(
            settle_open(&state, &mut slot, refused(false), false)
                .await
                .is_err()
        );
        assert_eq!(counts(&state), (1, 1));
        own.abandon_finishing();
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Once the task has seen the add end it isn't "being added" any more, even while it
    /// waits for the lock to end the pairing.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_add_that_is_over_is_not_reported_as_being_added() {
        let base = with_node(
            "d2",
            Duration::from_millis(100),
            vec![PAIRED],
            Duration::from_secs(5),
        )
        .await;
        let state = state_joining(&base, true).await;
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
        // Someone holds the pairing lock, so the task can't end the pairing yet.
        let held = state.node().own_pair.open.lock().await;
        let start = std::time::Instant::now();
        while state.node().own_pair.add_in_progress() && start.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let adding = state.node().own_pair.add_in_progress();
        assert!(!adding, "the add was reported as going on after it ended");
        assert_eq!(counts(&state), (0, 0), "the lock was held");
        // A refusal now (with nothing busy) is the plain one.
        let mut slot = None;
        let err = settle_open(&state, &mut slot, refused(true), adding)
            .await
            .unwrap_err();
        assert_eq!(err.message, dn_node::control::PAIRING_OPEN);
        drop(held);
        assert!(ended(&state, Duration::from_secs(20)).await);
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Delete all waits for a task that is in the middle of ending a pairing (it holds the
    /// lock), so it is never abandoned half-way.
    #[cfg(unix)]
    #[tokio::test]
    async fn delete_all_waits_for_an_end_in_progress() {
        let base = with_node("d3", Duration::from_secs(60), vec![], Duration::ZERO).await;
        let state = state_joining(&base, true).await;
        assert_eq!(cancel_within(&state, ADD_CAP).await, Closed::Finishing);
        let held = state.node().own_pair.open.lock().await;
        let closing = tokio::spawn({
            let state = state.clone();
            async move { close(&state).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!closing.is_finished(), "close didn't wait for the lock");
        assert!(
            state.node().own_pair.add_in_progress(),
            "the task was abandoned before the lock was had"
        );
        drop(held);
        tokio::time::timeout(Duration::from_secs(20), closing)
            .await
            .unwrap()
            .unwrap();
        assert!(!state.node().own_pair.add_in_progress());
        assert!(state.node().own_pair.open.lock().await.is_none());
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

    /// Nothing the licence allows fits: no code is shown, and the error says so with its own
    /// code, not as a failure of the Node. A device the licence has no room for after the code
    /// was shown ends the pairing with the numbers for the screen.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_pairing_the_licence_has_no_room_for_says_so() {
        let full = r#"{"type":"limit_reached","class":"computer","counts":{"computers":2,"phones":1},"limits":{"computers":2,"phones":1}}"#;
        let base = short_folder("full");
        let dir = base.join("node");
        fake_node(&dir, Some(full)).await;
        let mut slot = None;
        let Err(refused) = open_with(&mut slot, &dir, "192.168.1.2:7443".into()).await else {
            panic!("no pairing should open");
        };
        assert_eq!(refused.error.code, "node_pair_full");
        assert!(refused.error.message.contains("room for 2 computers"));
        assert!(!refused.held_elsewhere);
        assert!(slot.is_none());
        let _ = std::fs::remove_dir_all(&base);

        // After the code: the progress carries the numbers, and it is over.
        let own = Own::default();
        let mut progress = PairProgress::Waiting { expires_at: 9 };
        let room = dn_node::device_limits::Room {
            counts: dn_node::device_limits::Counts {
                computers: 2,
                phones: 0,
            },
            limits: Some(dn_node::device_limits::Limits {
                computers: 2,
                phones: 1,
            }),
        };
        let full = room
            .check(dn_node::device_limits::Class::Computer)
            .unwrap_err();
        apply(&own, &mut progress, PairEvent::Full(full));
        assert_eq!(
            progress,
            PairProgress::Full {
                kind: "computer".into(),
                computers: 2,
                max_computers: 2,
                phones: 0,
                max_phones: 1,
            }
        );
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

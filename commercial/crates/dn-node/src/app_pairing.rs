// SPDX-License-Identifier: Elastic-2.0
//! A paired desktop opens a pairing on the Node (protocol minor 11; ADR-0014 §2: "on an
//! already paired device, the user starts pairing", and the device that started it confirms).
//!
//! The Node runs the pairing exactly as `dn node pair` does: the same control session
//! (`control::session_io`) over an in-memory pipe instead of the control socket. A driver
//! task plays `dn node pair`'s part on the other end of the pipe: it sends the request,
//! reads the offer, the joining device and the result, and keeps where it stands for the
//! desktop's polls. The desktop's answer to the check numbers is the driver's `Confirm`.
//!
//! One pairing at a time on the whole Node (the control session refuses a second one), and
//! only the desktop that opened it can see its progress, answer or close it. A phone and
//! another Node can't open one. A joining device the person doesn't answer for
//! [`ANSWER_LIMIT`] is declined, so an abandoned dialog can't hold the Node's one pairing.

use dn_sync::transport::{Message, PairProgress};
use dn_sync_engine::node_wire;

#[cfg(unix)]
pub(crate) use unix::{AppPairings, cancel_for, handle};

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::control::{self, MAX_LINE, NodeOps, Records, Reply, Request};
    use crate::{Shared, now_secs};
    use dn_sync::devices::{Device, DeviceKind};
    use dn_sync::identity::DeviceId;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
    use tokio::sync::oneshot;

    /// How long a device that proved the code waits for the person to compare the numbers.
    const ANSWER_LIMIT: Duration = if cfg!(test) {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(5 * 60)
    };
    /// How long the Node has to answer the request to open a pairing.
    const OPEN_LIMIT: Duration = Duration::from_secs(20);
    /// How long an answer waits for the Node to finish adding (or declining) the device.
    const FINISH_LIMIT: Duration = Duration::from_secs(10);
    /// How often a waiting pairing looks whether its code stopped working.
    const LOOK: Duration = if cfg!(test) {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(1)
    };

    /// The pairing a desktop opened, shared with its driver task.
    struct State {
        progress: PairProgress,
        /// Present while the numbers wait for the person's answer.
        answer: Option<oneshot::Sender<bool>>,
    }

    struct Active {
        owner: DeviceId,
        state: Arc<Mutex<State>>,
        /// Closes the pairing: dropping the pipe is what `dn node pair` closing does.
        cancel: Option<oneshot::Sender<()>>,
    }

    /// The one pairing a desktop may have open on this Node (the Node's pairing slot allows
    /// one in all; this keeps who opened it).
    #[derive(Default)]
    pub(crate) struct AppPairings {
        active: Mutex<Option<Active>>,
    }

    /// A name for one joining device's attempt, never used twice by this Node run.
    fn next_attempt() -> String {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{t:x}-{n}")
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn finished(p: &PairProgress) -> bool {
        !matches!(
            p,
            PairProgress::Waiting { .. } | PairProgress::Joining { .. }
        )
    }

    fn refused(reason: &str, detail: &str) -> Message {
        Message::PairRefused {
            reason: reason.into(),
            detail: Some(detail.into()),
        }
    }

    pub(crate) async fn handle(shared: &Shared, from: &Device, message: Message) -> Message {
        match message {
            Message::PairStart { address, relay } => start(shared, from, address, relay).await,
            Message::PairStatus => Message::PairProgress(progress(shared, from.id)),
            Message::PairAnswer {
                accepted,
                attempt,
                numbers,
            } => answer(shared, from.id, accepted, &attempt, &numbers).await,
            Message::PairCancel => {
                cancel(shared, from.id);
                free_slot(shared).await;
                Message::Done
            }
            _ => Message::Refused {
                reason: "This Node doesn't expect that message.".into(),
            },
        }
    }

    fn progress(shared: &Shared, owner: DeviceId) -> PairProgress {
        match lock(&shared.app_pairings.active).as_ref() {
            Some(a) if a.owner == owner => lock(&a.state).progress.clone(),
            _ => PairProgress::None,
        }
    }

    /// A device that was removed loses the pairing it opened, with its code.
    pub(crate) fn cancel_for(shared: &Shared, owner: DeviceId) {
        cancel(shared, owner);
    }

    fn cancel(shared: &Shared, owner: DeviceId) {
        let mut slot = lock(&shared.app_pairings.active);
        if slot.as_ref().is_some_and(|a| a.owner == owner)
            && let Some(mut a) = slot.take()
            && let Some(tx) = a.cancel.take()
        {
            let _ = tx.send(());
        }
    }

    /// Acts only on an answer for the attempt and numbers being waited on: anything else (an
    /// answer for an earlier attempt, a replay, other numbers) changes nothing and gets the
    /// current progress back.
    async fn answer(
        shared: &Shared,
        owner: DeviceId,
        accepted: bool,
        attempt: &str,
        numbers: &str,
    ) -> Message {
        let state = {
            let slot = lock(&shared.app_pairings.active);
            match slot.as_ref() {
                Some(a) if a.owner == owner => a.state.clone(),
                _ => return Message::PairProgress(PairProgress::None),
            }
        };
        let sent = {
            let mut s = lock(&state);
            let current = matches!(
                &s.progress,
                PairProgress::Joining { attempt: a, numbers: n, .. } if a == attempt && n == numbers
            );
            if current {
                s.answer.take().map(|tx| tx.send(accepted))
            } else {
                None
            }
        };
        if sent.is_some() {
            // The driver turns the answer into the Node adding (or declining) the device;
            // report where that ended.
            let deadline = tokio::time::Instant::now() + FINISH_LIMIT;
            while matches!(lock(&state).progress, PairProgress::Joining { .. })
                && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let p = lock(&state).progress.clone();
        Message::PairProgress(p)
    }

    /// Waits (a moment) until the Node's one pairing slot is free: a cancelled pairing leaves
    /// it when its driver drops the pipe, a little after the cancel.
    async fn free_slot(shared: &Shared) {
        for _ in 0..100 {
            if shared.pairing.lock().await.is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn start(
        shared: &Shared,
        from: &Device,
        address: Option<String>,
        relay: Option<String>,
    ) -> Message {
        if from.kind != DeviceKind::Desktop {
            return refused(
                node_wire::PAIR_KIND,
                "Only a computer can pair another device.",
            );
        }
        if let Some(why) = NodeOps::pairing_refused(shared) {
            eprintln!("dn node: pairing from the app refused: {why}");
            return refused(
                node_wire::PAIR_LICENCE,
                "Pairing is off while the Node's licence can't be used.",
            );
        }
        // A pairing this desktop has open is closed for the new one (a screen that lost track
        // of it asks again); one that is another desktop's is not.
        let mine = {
            let slot = lock(&shared.app_pairings.active);
            slot.as_ref()
                .is_some_and(|a| a.owner == from.id && !finished(&lock(&a.state).progress))
        };
        if mine {
            cancel(shared, from.id);
            free_slot(shared).await;
        }
        // A pairing this desktop finished is replaced; one in progress (anyone's) is not.
        {
            let mut slot = lock(&shared.app_pairings.active);
            if let Some(a) = slot.as_ref()
                && !finished(&lock(&a.state).progress)
            {
                return busy();
            }
            *slot = None;
        }
        let request = match (relay, address) {
            (Some(relay), address) => Request::PairRelay { relay, address },
            (None, Some(address)) => Request::Pair { address },
            (None, None) => {
                return refused(
                    "failed",
                    "The Node needs an address or a Relay to put in the code.",
                );
            }
        };
        let (mine, theirs) = tokio::io::duplex(MAX_LINE);
        let (node_read, node_write) = tokio::io::split(mine);
        let (read, mut write) = tokio::io::split(theirs);
        let ops: Arc<dyn NodeOps> = Arc::new(shared.clone());
        let records = Records {
            db: shared.db.clone(),
            records: shared.records.clone(),
            secrets: shared.secrets.clone(),
        };
        let (node, pairing) = (shared.keys.public(), shared.pairing.clone());
        tokio::spawn(async move {
            if let Err(e) =
                control::session_io(node_read, node_write, node, pairing, &*ops, records).await
            {
                eprintln!("dn node: pairing for a desktop: {e}");
            }
        });
        let mut reader = BufReader::new(read);
        if send(&mut write, &request).await.is_err() {
            return unavailable();
        }
        let first = tokio::time::timeout(OPEN_LIMIT, receive(&mut reader)).await;
        let (link, expires_at) = match first {
            Ok(Ok(Some(Reply::Offer { link, expires_at }))) => (link, expires_at),
            Ok(Ok(Some(Reply::PairingOpen))) => return busy(),
            Ok(Ok(Some(Reply::LimitReached(full)))) => {
                return refused(node_wire::PAIR_FULL, &full.message());
            }
            Ok(Ok(Some(Reply::Error { message }))) => {
                eprintln!("dn node: couldn't open a pairing for a desktop: {message}");
                return refused("failed", &message);
            }
            other => {
                eprintln!("dn node: couldn't open a pairing for a desktop: {other:?}");
                return unavailable();
            }
        };
        let state = Arc::new(Mutex::new(State {
            progress: PairProgress::Waiting { expires_at },
            answer: None,
        }));
        let (cancel_tx, cancel_rx) = oneshot::channel();
        *lock(&shared.app_pairings.active) = Some(Active {
            owner: from.id,
            state: state.clone(),
            cancel: Some(cancel_tx),
        });
        tokio::spawn(drive(
            state,
            reader,
            write,
            expires_at,
            cancel_rx,
            shared.pairing.clone(),
        ));
        Message::PairOffer { link, expires_at }
    }

    fn busy() -> Message {
        refused(
            node_wire::PAIR_BUSY,
            "Your Node is busy with another pairing. Wait a moment, then try again.",
        )
    }

    fn unavailable() -> Message {
        Message::PairRefused {
            reason: node_wire::UNAVAILABLE.into(),
            detail: None,
        }
    }

    async fn send<W: tokio::io::AsyncWrite + Unpin>(
        write: &mut W,
        request: &Request,
    ) -> Result<(), String> {
        let mut text = serde_json::to_string(request).map_err(|e| e.to_string())?;
        text.push('\n');
        write
            .write_all(text.as_bytes())
            .await
            .map_err(|e| e.to_string())
    }

    async fn receive<R: AsyncRead + Unpin>(
        reader: &mut BufReader<R>,
    ) -> Result<Option<Reply>, String> {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(None);
        }
        serde_json::from_str(line.trim_end())
            .map(Some)
            .map_err(|_| "unreadable control message".into())
    }

    fn set(state: &Mutex<State>, progress: PairProgress) {
        let mut s = lock(state);
        s.progress = progress;
        s.answer = None;
    }

    /// Plays `dn node pair`'s part until the pairing ends, however it ends.
    async fn drive<R: AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
        state: Arc<Mutex<State>>,
        mut reader: BufReader<R>,
        mut write: W,
        expires_at: u64,
        mut cancel: oneshot::Receiver<()>,
        pairing: control::PairingState,
    ) {
        let mut look = tokio::time::interval(LOOK);
        let ended = loop {
            let reply = tokio::select! {
                _ = &mut cancel => break None,
                _ = look.tick() => {
                    // Five wrong proofs close the code before its time.
                    let closed = pairing.lock().await.as_ref()
                        .and_then(|p| p.offer.as_ref())
                        .is_some_and(|o| o.seconds_left(now_secs() as u64) == 0);
                    if closed && (now_secs() as u64) < expires_at
                        && matches!(lock(&state).progress, PairProgress::Waiting { .. })
                    {
                        break Some(PairProgress::Locked);
                    }
                    continue;
                }
                r = receive(&mut reader) => r,
            };
            match reply {
                Ok(Some(Reply::Joining {
                    name,
                    kind,
                    numbers,
                })) => {
                    let (tx, rx) = oneshot::channel();
                    {
                        let mut s = lock(&state);
                        s.progress = PairProgress::Joining {
                            name,
                            kind,
                            numbers,
                            attempt: next_attempt(),
                        };
                        s.answer = Some(tx);
                    }
                    let accepted = tokio::select! {
                        _ = &mut cancel => break None,
                        a = tokio::time::timeout(ANSWER_LIMIT, rx) => matches!(a, Ok(Ok(true))),
                    };
                    if send(&mut write, &Request::Confirm { accepted })
                        .await
                        .is_err()
                    {
                        break Some(PairProgress::Failed {
                            message: "The Node stopped the pairing.".into(),
                        });
                    }
                    lock(&state).answer = None;
                }
                Ok(Some(Reply::Paired { name })) => break Some(PairProgress::Paired { name }),
                Ok(Some(Reply::Declined)) => break Some(PairProgress::Declined),
                Ok(Some(Reply::LimitReached(full))) => break Some(full.progress()),
                Ok(Some(Reply::Error { message })) => {
                    break Some(if message == control::CODE_EXPIRED {
                        if (now_secs() as u64) + 1 >= expires_at {
                            PairProgress::Expired
                        } else {
                            PairProgress::Locked
                        }
                    } else {
                        PairProgress::Failed { message }
                    });
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {
                    break Some(PairProgress::Failed {
                        message: "The Node closed the pairing.".into(),
                    });
                }
            }
        };
        // Dropping the pipe ends the control session, which clears the Node's pairing slot.
        drop(write);
        drop(reader);
        if let Some(progress) = ended {
            set(&state, progress);
        } else {
            // Closed by the desktop: nothing to report to anyone.
            set(&state, PairProgress::None);
        }
    }
}

#[cfg(not(unix))]
pub(crate) use other::{cancel_for, handle};

#[cfg(not(unix))]
mod other {
    use super::*;

    pub(crate) fn cancel_for(_: &crate::Shared, _: dn_sync::DeviceId) {}

    pub(crate) async fn handle(
        _: &crate::Shared,
        _: &dn_sync::devices::Device,
        m: Message,
    ) -> Message {
        match m {
            Message::PairStart { .. } => Message::PairRefused {
                reason: node_wire::UNAVAILABLE.into(),
                detail: None,
            },
            Message::PairStatus | Message::PairAnswer { .. } => {
                Message::PairProgress(PairProgress::None)
            }
            _ => Message::Done,
        }
    }
}

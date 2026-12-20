//! How the app starts, as the window sees it. The window opens first and the database opens
//! on a thread of its own, so a start that takes a while (the one-time encryption of a
//! database made before encryption) can say what it is doing, and a start that can't finish
//! can say why instead of the app closing.

use crate::data_key::{PlainWhy, Protection};
use crate::error::IpcResult;
use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;
use tokio::sync::watch;

/// What the window shows. `Opening` is a start that has said nothing yet (it is not drawn).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    Opening,
    /// The database is being copied into an encrypted one.
    Encrypting,
    /// The app is open. `notice` is said once, over the app.
    /// `offer_recovery`: the recovery key's dialog opens by itself, once.
    Ready {
        notice: Option<Notice>,
        offer_recovery: bool,
    },
    /// The app can't open its data; `details` are the reason in its own words.
    Failed {
        details: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// This start encrypted a database that was plain.
    Encrypted,
    /// The data is stored plain, and why (the reason in its own words, for Copy details).
    NotEncrypted { reason: Reason, details: String },
}

/// Which line the window says; the details are shown only through Copy details.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The one-time encryption didn't finish; nothing was lost.
    EncryptionFailed,
    /// The system's password store can't keep a key.
    NoPasswordStore,
}

impl Notice {
    /// What the start says about how the data is stored: `migrated` when this start
    /// encrypted it, else why it is plain, if it is and there is a reason to say.
    pub fn of(protection: &Protection, migrated: bool) -> Option<Self> {
        if migrated {
            return Some(Self::Encrypted);
        }
        let Protection::Plain(why) = protection else {
            return None;
        };
        match why {
            PlainWhy::NotYetEncrypted => None,
            PlainWhy::EncryptionFailed(d) => Some(Self::NotEncrypted {
                reason: Reason::EncryptionFailed,
                details: d.clone(),
            }),
            PlainWhy::NoKeychain(d) | PlainWhy::KeychainRefused(d) => Some(Self::NotEncrypted {
                reason: Reason::NoPasswordStore,
                details: d.clone(),
            }),
        }
    }
}

/// The phase, kept for the window to read and to follow. Managed from the start.
pub struct Start(watch::Sender<Phase>);

impl Default for Start {
    fn default() -> Self {
        Self(watch::channel(Phase::Opening).0)
    }
}

impl Start {
    pub fn set(&self, phase: Phase) {
        // `send_replace`: it is kept even while no window is listening yet.
        self.0.send_replace(phase);
    }
}

/// The window follows the start: the phase now, then each change, until it is `Ready` or
/// `Failed`.
#[tauri::command]
pub async fn watch_start(start: State<'_, Start>, on_event: Channel<Phase>) -> IpcResult<()> {
    let mut rx = start.0.subscribe();
    loop {
        let phase = rx.borrow_and_update().clone();
        let last = matches!(phase, Phase::Ready { .. } | Phase::Failed { .. });
        if on_event.send(phase).is_err() || last || rx.changed().await.is_err() {
            return Ok(());
        }
    }
}

/// "Try again": the start runs again from the top, which is what a failed encryption or an
/// unavailable password store needs. Through the normal exit, so what a running app stops
/// at exit (tool servers, downloads, the window's place) is stopped.
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.request_restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_says_what_it_did_to_the_data() {
        let why = |w| Notice::of(&Protection::Plain(w), false);
        assert_eq!(Notice::of(&Protection::Encrypted, false), None);
        assert_eq!(
            Notice::of(&Protection::Encrypted, true),
            Some(Notice::Encrypted)
        );
        assert_eq!(why(PlainWhy::NotYetEncrypted), None);
        assert_eq!(
            why(PlainWhy::EncryptionFailed("disk full".into())),
            Some(Notice::NotEncrypted {
                reason: Reason::EncryptionFailed,
                details: "disk full".into()
            })
        );
        for w in [
            PlainWhy::NoKeychain("none".into()),
            PlainWhy::KeychainRefused("locked".into()),
        ] {
            assert!(matches!(
                why(w),
                Some(Notice::NotEncrypted {
                    reason: Reason::NoPasswordStore,
                    ..
                })
            ));
        }
    }

    #[test]
    fn a_window_that_comes_late_gets_the_phase_the_start_is_in() {
        let start = Start::default();
        start.set(Phase::Encrypting);
        start.set(Phase::Ready {
            notice: None,
            offer_recovery: false,
        });
        let rx = start.0.subscribe();
        assert_eq!(
            *rx.borrow(),
            Phase::Ready {
                notice: None,
                offer_recovery: false
            }
        );
    }

    #[test]
    fn phases_reach_the_page_as_tagged_objects() {
        let json = |p: &Phase| serde_json::to_string(p).unwrap();
        assert_eq!(json(&Phase::Encrypting), r#"{"kind":"encrypting"}"#);
        assert_eq!(
            json(&Phase::Ready {
                notice: Some(Notice::Encrypted),
                offer_recovery: true
            }),
            r#"{"kind":"ready","notice":{"kind":"encrypted"},"offer_recovery":true}"#
        );
        assert_eq!(
            json(&Phase::Failed {
                details: "x".into()
            }),
            r#"{"kind":"failed","details":"x"}"#
        );
    }
}

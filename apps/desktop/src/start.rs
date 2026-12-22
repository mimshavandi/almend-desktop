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
    /// The app can't start; `details` are the reason in its own words. `opened` says the
    /// database did open and a later step failed.
    Failed {
        details: String,
        opened: bool,
    },
}

/// A start that couldn't finish, and how far it got.
#[derive(Debug)]
pub enum Failure {
    /// The database didn't open (or the start stopped before it did).
    Open(String),
    /// The database opened and a later step failed.
    Finish(String),
}

impl Failure {
    pub fn details(&self) -> &str {
        match self {
            Self::Open(d) | Self::Finish(d) => d,
        }
    }

    /// The phase that says so. The details leave the computer only when the person copies
    /// them, and they name the home folder, so it is shortened to `~`.
    pub fn phase(&self) -> Phase {
        Phase::Failed {
            details: without_home(self.details()),
            opened: matches!(self, Self::Finish(_)),
        }
    }
}

/// `text` with the home folder written as `~`: details are copied into reports.
fn without_home(text: &str) -> String {
    let mut out = text.to_string();
    for var in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(var) {
            out = replace_path(&out, &home.to_string_lossy(), "~");
        }
    }
    out
}

/// `text` with the path `home` replaced by `to`, but only where `home` is a whole path: not
/// followed or preceded by more of a name (`/Users/bob` is not in `/Users/bobby`, nor in
/// `/mnt/Users/bob`). Letters' case is ignored on Windows, where paths are.
fn replace_path(text: &str, home: &str, to: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    if home.len() < 2 {
        return text.to_string();
    }
    let name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let hit = text.is_char_boundary(i)
            && text.is_char_boundary((i + home.len()).min(text.len()))
            && text
                .get(i..i + home.len())
                .is_some_and(|part| same(part, home))
            && !text[..i].chars().next_back().is_some_and(name_char)
            && !text[i + home.len()..].chars().next().is_some_and(name_char);
        if hit {
            out.push_str(to);
            i += home.len();
        } else {
            let c = text[i..].chars().next().expect("a character");
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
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
                details: without_home(d),
            }),
            PlainWhy::NoKeychain(d) | PlainWhy::KeychainRefused(d) => Some(Self::NotEncrypted {
                reason: Reason::NoPasswordStore,
                details: without_home(d),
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

/// How the main database is stored, for Settings › About › Stored on this computer.
#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DataProtection {
    Encrypted,
    NotEncrypted { reason: Reason },
}

impl DataProtection {
    pub fn of(protection: &Protection) -> Self {
        match protection {
            Protection::Encrypted => Self::Encrypted,
            Protection::Plain(PlainWhy::NoKeychain(_) | PlainWhy::KeychainRefused(_)) => {
                Self::NotEncrypted {
                    reason: Reason::NoPasswordStore,
                }
            }
            Protection::Plain(PlainWhy::EncryptionFailed(_) | PlainWhy::NotYetEncrypted) => {
                Self::NotEncrypted {
                    reason: Reason::EncryptionFailed,
                }
            }
        }
    }
}

#[tauri::command]
pub async fn data_protection(state: crate::commands::AppStateRef<'_>) -> IpcResult<DataProtection> {
    Ok(DataProtection::of(&state.protection))
}

/// "Try again": the start runs again from the top, which is what a failed encryption or an
/// unavailable password store needs. Through the normal exit, so what a running app stops
/// at exit (tool servers, downloads, the window's place) is stopped. Only where Try again is
/// offered: a start that failed, or one that opened the data plain and said why.
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle, start: State<'_, Start>) -> IpcResult<()> {
    let offered = matches!(
        &*start.0.borrow(),
        Phase::Failed { .. }
            | Phase::Ready {
                notice: Some(Notice::NotEncrypted { .. }),
                ..
            }
    );
    if !offered {
        return Err(crate::error::IpcError::invalid(
            "Almend is not in a state where it starts again.",
        ));
    }
    app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_says_how_the_data_is_stored() {
        let json = |p: &Protection| serde_json::to_string(&DataProtection::of(p)).unwrap();
        assert_eq!(json(&Protection::Encrypted), r#"{"state":"encrypted"}"#);
        assert_eq!(
            json(&Protection::Plain(PlainWhy::NoKeychain("x".into()))),
            r#"{"state":"not_encrypted","reason":"no_password_store"}"#
        );
        assert_eq!(
            json(&Protection::Plain(PlainWhy::EncryptionFailed("x".into()))),
            r#"{"state":"not_encrypted","reason":"encryption_failed"}"#
        );
    }

    #[test]
    fn only_a_whole_path_becomes_a_tilde() {
        let r = |t: &str| replace_path(t, "/Users/bob", "~");
        assert_eq!(r("in /Users/bob/data: full"), "in ~/data: full");
        assert_eq!(r("in /Users/bob: full"), "in ~: full");
        assert_eq!(r("/Users/bob"), "~");
        assert_eq!(r("/Users/bobby/data"), "/Users/bobby/data");
        assert_eq!(r("/Users/bob.old/data"), "/Users/bob.old/data");
        assert_eq!(r("/mnt/Users/bob/data"), "/mnt/Users/bob/data");
        assert_eq!(r("/Users/bob and /Users/bobby"), "~ and /Users/bobby");
        assert_eq!(r("ünï /Users/bob/ü"), "ünï ~/ü");
        // A home of "/" or one character is never replaced: it would be every slash.
        assert_eq!(replace_path("a/b", "/", "~"), "a/b");
        // A home written with a trailing separator still matches the path inside it.
        assert_eq!(replace_path("/Users/bob/x", "/Users/bob/", "~"), "~/x");
        if cfg!(windows) {
            assert_eq!(
                replace_path(r"c:\users\bob\x", r"C:\Users\bob", "~"),
                r"~\x"
            );
        }
    }

    #[test]
    fn details_name_the_home_folder_as_a_tilde() {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .unwrap();
        let home = home.to_string_lossy().to_string();
        let said = format!("could not open the local database in {home}/data/almend: disk full");
        let Phase::Failed { details, opened } = Failure::Open(said.clone()).phase() else {
            panic!("not failed");
        };
        assert_eq!(
            details,
            "could not open the local database in ~/data/almend: disk full"
        );
        assert!(!opened);
        assert!(matches!(
            Failure::Finish(said).phase(),
            Phase::Failed { opened: true, .. }
        ));
        let Some(Notice::NotEncrypted { details, .. }) = Notice::of(
            &Protection::Plain(PlainWhy::EncryptionFailed(format!("{home}/x"))),
            false,
        ) else {
            panic!("no notice");
        };
        assert_eq!(details, "~/x");
    }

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
                details: "x".into(),
                opened: true
            }),
            r#"{"kind":"failed","details":"x","opened":true}"#
        );
    }
}

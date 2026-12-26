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
    /// The data is encrypted and the password store has no key for it: the window asks for
    /// the recovery key.
    KeyMissing {
        details: String,
    },
    /// The data folder can't be read at all.
    Unreadable {
        details: String,
    },
}

/// A start that couldn't finish, and how far it got.
#[derive(Debug)]
pub enum Failure {
    /// The database didn't open (or the start stopped before it did).
    Open(String),
    /// The database opened and a later step failed.
    Finish(String),
    /// The key to the encrypted data isn't here.
    KeyMissing(String),
    /// The data folder can't be read.
    Unreadable(String),
}

impl Failure {
    pub fn details(&self) -> &str {
        match self {
            Self::Open(d) | Self::Finish(d) | Self::KeyMissing(d) | Self::Unreadable(d) => d,
        }
    }

    /// The phase that says so. The details leave the computer only when the person copies
    /// them, and they name the home folder, so it is shortened to `~`.
    pub fn phase(&self) -> Phase {
        let details = without_home(self.details());
        match self {
            Self::Open(_) | Self::Finish(_) => Phase::Failed {
                details,
                opened: matches!(self, Self::Finish(_)),
            },
            Self::KeyMissing(_) => Phase::KeyMissing { details },
            Self::Unreadable(_) => Phase::Unreadable { details },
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
    /// This start copied the earlier app's data, models and keys here (see
    /// [`crate::old_install`]). The earlier ones are untouched.
    BroughtOver {
        data_files: u64,
        model_files: u64,
        keys: usize,
        /// Keys the earlier keychain wouldn't give: added again in Settings.
        skipped: Vec<String>,
    },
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
pub struct Start(watch::Sender<Phase>, std::sync::atomic::AtomicBool);

impl Default for Start {
    fn default() -> Self {
        Self(watch::channel(Phase::Opening).0, false.into())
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
        let last = matches!(
            phase,
            Phase::Ready { .. }
                | Phase::Failed { .. }
                | Phase::KeyMissing { .. }
                | Phase::Unreadable { .. }
        );
        if on_event.send(phase).is_err() || last || rx.changed().await.is_err() {
            return Ok(());
        }
    }
}

/// How the main database is stored, for Settings › General › Stored on this computer.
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

/// Where the data is, for the two commands below, which work before there is an app state.
fn data_files() -> IpcResult<std::path::PathBuf> {
    crate::data_dir()
        .map(|d| d.join(dn_store::paths::DB_FILE))
        .ok_or_else(|| {
            crate::error::IpcError::new("internal", "There is no folder for Almend's data.")
        })
}

/// The key-missing window's one action at a time: held while a recovery key is checked or
/// the data is moved aside, and kept for good once either has worked (the app then starts
/// again), so the other can't run after it, nor the same one twice.
struct Claim<'a> {
    flag: &'a std::sync::atomic::AtomicBool,
    kept: bool,
}

impl Claim<'_> {
    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.flag.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

fn only_while_key_is_missing(start: &Start) -> IpcResult<Claim<'_>> {
    use std::sync::atomic::Ordering::SeqCst;
    let waiting = matches!(&*start.0.borrow(), Phase::KeyMissing { .. });
    if waiting
        && start
            .1
            .compare_exchange(false, true, SeqCst, SeqCst)
            .is_ok()
    {
        Ok(Claim {
            flag: &start.1,
            kept: false,
        })
    } else {
        Err(crate::error::IpcError::invalid(
            "Almend isn't waiting for a recovery key.",
        ))
    }
}

/// "Open my data": the recovery key typed in the key-missing window. Wrong shape and a key
/// that doesn't open this data are told apart (`recovery_shape`, `recovery_wrong`). On success
/// the password store has a key again and the app starts again, here, so that nothing else
/// runs in between.
#[tauri::command]
pub async fn recover_with_key(
    app: tauri::AppHandle,
    start: State<'_, Start>,
    text: String,
) -> IpcResult<()> {
    use crate::data_key::RecoverError;
    let claim = only_while_key_is_missing(&start)?;
    let key = crate::recovery_key::RecoveryKey::parse(&text).map_err(|_| {
        crate::error::IpcError::new(
            "recovery_shape",
            "That isn't a recovery key. It has 14 groups of four letters and digits.",
        )
    })?;
    let db = data_files()?;
    tokio::task::spawn_blocking(move || {
        crate::data_key::recover(&db, &dn_secrets::KeyringStore::default(), &key)
    })
    .await
    .map_err(|e| crate::error::IpcError::new("internal", e.to_string()))?
    .map_err(|e| match e {
        RecoverError::Wrong => crate::error::IpcError::new(
            "recovery_wrong",
            "That recovery key doesn't open this data. Check it for a typo.",
        ),
        RecoverError::MoveUnfinished => crate::error::IpcError::new(
            "recovery_pending",
            "Almend is part-way through setting your old data aside. Choose Start with an empty Almend to finish, or close and open Almend again.",
        ),
        RecoverError::Other(e) => crate::error::IpcError::new("recovery_key", e.to_string()),
    })?;
    claim.keep();
    app.request_restart();
    Ok(())
}

/// What the page is told when moving the data aside fails. The messages that say what to do
/// themselves have nothing put in front of them.
fn set_aside_error(e: crate::data_key::OpenError) -> crate::error::IpcError {
    use crate::data_key::OpenError;
    match e {
        OpenError::MoveUnfinished => crate::error::IpcError::new("recovery_pending", e.to_string()),
        OpenError::AsideTaken(_) | OpenError::MarkerStays(_) => {
            crate::error::IpcError::new("io", e.to_string())
        }
        e => crate::error::IpcError::new("io", format!("Couldn't move the data aside. {e}")),
    }
}

/// "Start with an empty Almend": the encrypted data and its keys file are moved aside, not
/// deleted. The app starts again from here, which is a new install.
#[tauri::command]
pub async fn start_empty(app: tauri::AppHandle, start: State<'_, Start>) -> IpcResult<()> {
    let claim = only_while_key_is_missing(&start)?;
    let db = data_files()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    tokio::task::spawn_blocking(move || crate::data_key::set_aside(&db, stamp))
        .await
        .map_err(|e| crate::error::IpcError::new("internal", e.to_string()))?
        .map_err(set_aside_error)?;
    claim.keep();
    app.request_restart();
    Ok(())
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
            | Phase::KeyMissing { .. }
            | Phase::Unreadable { .. }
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
    #[test]
    fn moving_aside_that_fails_is_told_in_its_own_words_or_with_the_generic_prefix() {
        use crate::data_key::OpenError;
        let e = set_aside_error(OpenError::MoveUnfinished);
        assert_eq!(e.code, "recovery_pending");
        let taken = set_aside_error(OpenError::AsideTaken("/data/x".into()));
        assert_eq!(
            taken.message,
            "Couldn't move your data aside: a file named /data/x is already in the data folder. Move it somewhere else, then open Almend again."
        );
        let other = set_aside_error(OpenError::KeysFile(
            "/data/k".into(),
            std::io::Error::other("denied"),
        ));
        assert!(other.message.starts_with("Couldn't move the data aside. "));
    }

    use super::*;

    #[test]
    fn a_missing_key_and_an_unreadable_folder_have_phases_of_their_own() {
        let json = |f: Failure| serde_json::to_string(&f.phase()).unwrap();
        assert_eq!(
            json(Failure::KeyMissing("no key".into())),
            r#"{"kind":"key_missing","details":"no key"}"#
        );
        assert_eq!(
            json(Failure::Unreadable("no disk".into())),
            r#"{"kind":"unreadable","details":"no disk"}"#
        );
    }

    #[test]
    fn the_two_commands_before_the_app_exists_work_only_while_the_key_is_missing() {
        let start = Start::default();
        for phase in [
            Phase::Opening,
            Phase::Encrypting,
            Phase::Failed {
                details: String::new(),
                opened: false,
            },
            Phase::Unreadable {
                details: String::new(),
            },
            Phase::Ready {
                notice: None,
                offer_recovery: false,
            },
        ] {
            start.set(phase);
            assert!(only_while_key_is_missing(&start).is_err());
        }
        start.set(Phase::KeyMissing {
            details: String::new(),
        });
        // One action at a time: a second can't start while the first is checking...
        let first = only_while_key_is_missing(&start).unwrap();
        assert!(only_while_key_is_missing(&start).is_err());
        // ...a failed one lets the person try again...
        drop(first);
        let second = only_while_key_is_missing(&start).unwrap();
        // ...and one that worked (the app is starting again) shuts the other out for good.
        second.keep();
        assert!(only_while_key_is_missing(&start).is_err());
    }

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

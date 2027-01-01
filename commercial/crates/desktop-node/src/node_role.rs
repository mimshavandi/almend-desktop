// SPDX-License-Identifier: Elastic-2.0
//! This computer's Node role (ADR-0025 §1, §9; the screens are #810).
//!
//! Every desktop includes the Node runtime (`dn-node`), but holds the role only once Almend Pro or a
//! trial is activated on it. The Node's folder is `node` inside the app's data folder, with
//! its own secret store (the system keychain under the Node's service name): its keys and its
//! licence are not the app's own device keys.
//!
//! **No licence check lives here.** [`status`] and [`activate`] call `dn_node::role`, which uses
//! the functions the Node itself starts with and re-checks daily, so the app and the Node
//! can't disagree about whether the Node may work. Nothing here starts or stops the Node: it
//! listens, owns mailboxes and runs jobs only once a device is paired or a job is on (later
//! changes), and a lapsed licence keeps the role, keys and data.
//!
//! The Node engine builds only on Unix today (#261), so on Windows the role can't be taken yet
//! and says so, rather than leaving a role that can't run.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use dn_node::config::SecretsConfig;
use dn_node::role::{Activation, RoleState, Status};
use dn_secrets::{Secret, SecretId};
use dn_sync::identity::DeviceId;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// What Settings › Devices shows about the role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum RoleView {
    /// Almend Pro or a trial hasn't been activated on this computer.
    NotActive,
    /// This computer is the Node. `licence.state` is `ended` once the licence lapses: the
    /// role, keys and data stay, and a new licence resumes it.
    Active {
        licence: Status,
        /// The Node is listening now. It is off until a device is paired from this computer
        /// or was paired before, and while the app is closed (ADR-0025 A1).
        network: bool,
    },
    /// A licence was received (a trial, a purchase or a restore) but the Node couldn't be set
    /// up. The licence is kept, so nothing is lost and the person can try again.
    Failed {
        /// What went wrong, in the words of the Node's own check.
        reason: String,
        /// When the kept licence ends, if it has an end (Unix seconds).
        ends_at: Option<i64>,
    },
}

/// Where a licence is kept while this computer couldn't take the Node role with it.
fn pending_id() -> SecretId {
    SecretId::device("node.pending_activation")
}

#[derive(Serialize, serde::Deserialize)]
struct Pending {
    licence: String,
    refresh_token: Option<String>,
    reason: String,
}

/// The code of the error for a kept record that can't be read: the page shows it as a failed
/// set-up, so Discard is there.
const DAMAGED: &str = "node_role_damaged";

fn read_pending(state: &AppState) -> IpcResult<Option<Pending>> {
    match state.secret_store().get(&pending_id()) {
        Ok(None) => Ok(None),
        Ok(Some(text)) => serde_json::from_str(text.expose()).map(Some).map_err(|_| {
            IpcError::new(
                DAMAGED,
                "The kept licence's record is damaged. Discard it, then start again from Settings › Plan.",
            )
        }),
        Err(e) => Err(IpcError::new(
            "node_role",
            format!("the keychain couldn't be read ({e})"),
        )),
    }
}

fn keep_pending(state: &AppState, p: &Pending) -> Result<(), String> {
    let text = serde_json::to_string(p).map_err(|e| e.to_string())?;
    state
        .secret_store()
        .set(&pending_id(), &Secret::new(text))
        .map_err(|e| e.to_string())
}

/// Forgets the kept licence: the Node was made, or the person started over.
pub(crate) fn forget_pending(state: &AppState) {
    let _ = state.secret_store().delete(&pending_id());
}

fn node_dir(state: &AppState) -> IpcResult<PathBuf> {
    state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| IpcError::new("node_role", "this app has no data folder to keep a Node in"))
}

fn now() -> i64 {
    dn_store::now_ms() / 1000
}

fn view(state: RoleState) -> RoleView {
    match state {
        RoleState::NotActive => RoleView::NotActive,
        RoleState::Active { licence, .. } => RoleView::Active {
            licence,
            network: false,
        },
    }
}

fn read(dir: &Path) -> IpcResult<RoleView> {
    dn_node::role::state(dir, &|k| std::env::var_os(k), now())
        .map(view)
        .map_err(|e| IpcError::new("node_role", e))
}

fn take(
    dir: &Path,
    holder: DeviceId,
    name: String,
    secrets: SecretsConfig,
    licence: &str,
    refresh_token: Option<&str>,
) -> IpcResult<RoleView> {
    let a = Activation {
        data_dir: dir,
        name,
        holder,
        listen: dn_node::config::DEFAULT_LISTEN
            .parse()
            .expect("a fixed address"),
        time_zone: dn_node::zone::system_name(
            &|k| std::env::var_os(k),
            Path::new("/etc/localtime"),
        )
        .map_err(|e| IpcError::new("node_role", e))?,
        secrets,
    };
    dn_node::role::activate_with(&a, licence, refresh_token, &|k| std::env::var_os(k), now())
        .map_err(|e| IpcError::new("node_licence", e))?;
    read(dir)
}

/// Whether this computer holds the role: its folder has a `node.json`.
pub fn is_active(state: &AppState) -> bool {
    node_dir(state)
        .map(|d| dn_node::config::NodeConfig::path(&d).exists())
        .unwrap_or(false)
}

/// "Delete all local data" for the role: the Node's keys, licence, database and folder. Blocking
/// (the keychain). Nothing happens when this computer holds no role. The Node is stopped and
/// kept from starting before this (`node_run::block_for_delete`, lifted by its guard).
pub fn delete_all(state: &AppState) -> Result<(), String> {
    match state.data_dir() {
        Some(d) => {
            forget_pending(state);
            dn_node::role::delete_all(&d.join("node"), &|k| std::env::var_os(k))
        }
        None => Ok(()),
    }
}

/// Where the role stands. Reads the keychain, so it runs off the async threads.
pub async fn status(state: &AppState) -> IpcResult<RoleView> {
    let dir = node_dir(state)?;
    let view = tokio::task::spawn_blocking(move || read(&dir))
        .await
        .map_err(|e| IpcError::new("node_role", e.to_string()))??;
    let view = with_kept(state, view)?;
    Ok(with_network(view, state.node().run.is_on().await))
}

/// `view` with whether the Node listens now: only a computer that holds the role has one.
fn with_network(mut view: RoleView, on: bool) -> RoleView {
    if let RoleView::Active { network, .. } = &mut view {
        *network = on;
    }
    view
}

/// `view` as the page shows it: a Node on this computer clears a stale kept licence (its read
/// failed after the set-up worked); no Node with a kept licence is a failed set-up, and a kept
/// record that can't be read is one too, so Discard is there.
fn with_kept(state: &AppState, view: RoleView) -> IpcResult<RoleView> {
    if view != RoleView::NotActive {
        if matches!(view, RoleView::Active { .. }) {
            forget_pending(state);
        }
        return Ok(view);
    }
    Ok(match read_pending(state) {
        Ok(None) => view,
        Ok(Some(p)) => RoleView::Failed {
            ends_at: dn_node::licence::expires_at(&p.licence),
            reason: p.reason,
        },
        Err(e) if e.code == DAMAGED => RoleView::Failed {
            reason: e.message,
            ends_at: None,
        },
        Err(e) => return Err(e),
    })
}

/// Refuses when this computer is already a paired device of a Node (a `sync_node_link` row in
/// its database). Two Nodes for one group would each think they hold the role, and the move
/// to a new Node is its own path (Move the Node), which asks the old Node first. So the person
/// is told to leave the old group, or to move the Node here, and nothing is changed.
///
/// A record that can't be read (its Node's device entry is gone, or its id is damaged) counts
/// as paired: this can't tell a stale record from a live one, and a wrong guess would make a
/// second Node. Forgetting the Node clears it here only: the old Node still lists this
/// computer, so the messages point to Unpair first for a Node that still runs.
pub(crate) fn refuse_if_paired(db: &rusqlite::Connection) -> IpcResult<()> {
    match dn_sync::link::get(db) {
        Ok(None) => Ok(()),
        Ok(Some(link)) => Err(IpcError::new(
            "node_role_paired",
            format!(
                "This computer is paired with your Node, {name}, so it can't become a second \
                 one. Nothing was changed. To make this computer your Node, choose Move the \
                 Node here. To start a new Node instead, choose Unpair this device first, or \
                 Forget this Node if {name} is gone.",
                name = link.node.name
            ),
        )),
        Err(e) => {
            tracing::warn!("this computer's pairing record can't be read: {e}");
            Err(IpcError::new(
                "node_role_paired",
                "This computer's record of the Node it is paired with can't be read, so it \
                 can't tell whether it already belongs to a group. Nothing was changed. Choose \
                 Forget this Node to clear the record, then try again. If that Node still runs, \
                 remove this computer from its devices first.",
            ))
        }
    }
}

/// Makes this computer the Node when `licence` is an Almend Pro or trial licence in force.
pub async fn activate(state: &AppState, licence: String) -> IpcResult<RoleView> {
    activate_with(state, licence, None).await
}

/// [`activate`] with the refresh token that came with the licence, kept in the same step: if
/// either can't be kept, this computer is left as it was. When the licence is good but the
/// Node can't be set up (the keychain, say), the licence is kept apart so that
/// [`retry`] can use it, and `status` says so ([`RoleView::Failed`]).
pub async fn activate_with(
    state: &AppState,
    licence: String,
    refresh_token: Option<String>,
) -> IpcResult<RoleView> {
    if cfg!(windows) {
        return Err(IpcError::new(
            "node_role",
            "The Node isn't available on Windows yet (#261). Nothing was changed.",
        ));
    }
    refuse_if_paired(&*state.db()?)?;
    // A licence that won't do is refused here, with nothing kept.
    dn_node::role::check_licence(&licence, now()).map_err(|e| IpcError::new("node_licence", e))?;
    let dir = node_dir(state)?;
    let holder = crate::node::keys(state)?.id();
    let name = crate::node::device_name();
    let (licence_for_keep, token_for_keep) = (licence.clone(), refresh_token.clone());
    let made = tokio::task::spawn_blocking(move || {
        take(
            &dir,
            holder,
            name,
            SecretsConfig::Keychain,
            &licence,
            refresh_token.as_deref(),
        )
    })
    .await
    .map_err(|e| IpcError::new("node_role", e.to_string()))?;
    settle(state, made, licence_for_keep, token_for_keep)
}

/// What follows an attempt to take the role: a Node clears any kept licence; a failure keeps
/// the licence for another try, and says so when even that couldn't be done.
fn settle(
    state: &AppState,
    made: IpcResult<RoleView>,
    licence: String,
    refresh_token: Option<String>,
) -> IpcResult<RoleView> {
    match made {
        Ok(view) => {
            forget_pending(state);
            Ok(view)
        }
        Err(mut e) => {
            let kept = Pending {
                licence,
                refresh_token,
                reason: e.message.clone(),
            };
            if let Err(why) = keep_pending(state, &kept) {
                tracing::warn!("the licence couldn't be kept for a second try: {why}");
                e.message.push_str(
                    " The licence couldn't be kept for another try either, so start again from Settings › Plan.",
                );
            }
            Err(e)
        }
    }
}

/// Tries again to make this computer the Node with the licence kept by a failed activation.
/// Does nothing when none is kept. A kept licence that no longer checks (it ended, or can't
/// be used) is dropped, and the answer says so: trying again could never work.
pub async fn retry(state: &AppState) -> IpcResult<RoleView> {
    let Some(p) = read_pending(state)? else {
        return status(state).await;
    };
    if let Err(why) = dn_node::role::check_licence(&p.licence, now()) {
        forget_pending(state);
        return Err(IpcError::new(
            "node_licence",
            format!("{why} The kept licence was discarded."),
        ));
    }
    activate_with(state, p.licence, p.refresh_token).await
}

/// Forgets the licence a failed activation kept, when the person chooses to.
pub async fn discard(state: &AppState) -> IpcResult<RoleView> {
    forget_pending(state);
    status(state).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_sync::identity::DeviceKeys;

    fn folder(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "almend-role-{tag}-{}-{}",
            std::process::id(),
            dn_store::now_ms()
        ))
    }

    /// No Node without Almend Pro: a file that isn't a licence is refused with the Node's own words,
    /// and no Node folder, key or keychain entry is made.
    #[test]
    fn a_file_that_is_no_licence_makes_no_node() {
        let base = folder("junk");
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("node");
        let holder = DeviceKeys::generate().unwrap().id();
        let err = take(
            &dir,
            holder,
            "Desk".into(),
            SecretsConfig::InsecurePlaintext,
            "not a licence",
            None,
        )
        .unwrap_err();
        assert_eq!(err.code, "node_licence");
        assert!(
            err.message.contains("Nothing was changed"),
            "{}",
            err.message
        );
        assert!(!dir.exists());
        assert_eq!(read(&dir).unwrap(), RoleView::NotActive);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A licence kept for a failed set-up shows as `Failed` with the cause, survives reading,
    /// and is dropped by Delete all. A licence that won't do is refused and keeps nothing.
    #[tokio::test]
    #[cfg_attr(windows, ignore = "the Node isn't available on Windows yet (#261)")]
    async fn a_kept_licence_shows_as_failed_and_delete_all_drops_it() {
        let base = folder("kept");
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        assert_eq!(status(&state).await.unwrap(), RoleView::NotActive);

        // Not a licence: refused, and nothing is kept for another try.
        let err = activate(&state, "not a licence".into()).await.unwrap_err();
        assert_eq!(err.code, "node_licence");
        assert_eq!(status(&state).await.unwrap(), RoleView::NotActive);

        keep_pending(
            &state,
            &Pending {
                licence: "kept text".into(),
                refresh_token: None,
                reason: "The keychain is locked.".into(),
            },
        )
        .unwrap();
        assert_eq!(
            status(&state).await.unwrap(),
            RoleView::Failed {
                reason: "The keychain is locked.".into(),
                ends_at: None
            }
        );
        // Trying again with a kept licence that no longer checks is refused, says it was
        // discarded, and nothing is kept: trying again could never work.
        let err = retry(&state).await.unwrap_err();
        assert_eq!(err.code, "node_licence");
        assert!(err.message.contains("discarded"), "{}", err.message);
        assert_eq!(status(&state).await.unwrap(), RoleView::NotActive);
        keep_pending(
            &state,
            &Pending {
                licence: "kept text".into(),
                refresh_token: None,
                reason: "again".into(),
            },
        )
        .unwrap();
        // Discard forgets it at the person's choice.
        assert_eq!(discard(&state).await.unwrap(), RoleView::NotActive);
        keep_pending(
            &state,
            &Pending {
                licence: "kept text".into(),
                refresh_token: None,
                reason: "once more".into(),
            },
        )
        .unwrap();

        delete_all(&state).unwrap();
        assert_eq!(status(&state).await.unwrap(), RoleView::NotActive);
        // Best effort: Windows refuses to delete a folder whose database is still open.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A keychain that refuses every write.
    struct Refuses;
    impl dn_secrets::SecretStore for Refuses {
        fn get(&self, _: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
            Ok(None)
        }
        fn set(&self, _: &SecretId, _: &Secret) -> Result<(), dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Unavailable("locked".into()))
        }
        fn delete(&self, _: &SecretId) -> Result<bool, dn_secrets::SecretError> {
            Ok(false)
        }
    }

    fn failed() -> IpcResult<RoleView> {
        Err(IpcError::new("node_licence", "The keychain is locked."))
    }

    /// A failed attempt keeps the licence and its token and shows as Failed; the next success
    /// clears them; a stale record is cleared when the role reads as active.
    #[tokio::test]
    async fn a_failed_attempt_keeps_the_licence_and_a_success_clears_it() {
        let base = folder("settle");
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        let token = "ab".repeat(32);
        let err = settle(&state, failed(), "kept text".into(), Some(token.clone())).unwrap_err();
        assert_eq!(err.message, "The keychain is locked.");
        let kept = read_pending(&state).unwrap().unwrap();
        assert_eq!(kept.licence, "kept text");
        assert_eq!(kept.refresh_token.as_deref(), Some(token.as_str()));
        assert!(matches!(
            status(&state).await.unwrap(),
            RoleView::Failed { .. }
        ));
        settle(&state, Ok(RoleView::NotActive), "kept text".into(), None).unwrap();
        assert!(read_pending(&state).unwrap().is_none());
        // Best effort: Windows refuses to delete a folder whose database is still open.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// When even the licence can't be kept, the error says so instead of losing it silently.
    #[test]
    fn an_unkeepable_licence_is_said_not_lost_silently() {
        let base = folder("unkept");
        std::fs::create_dir_all(&base).unwrap();
        let state =
            crate::test_host::reopen_for_tests(&base.join("app.db"), std::sync::Arc::new(Refuses));
        let err = settle(&state, failed(), "kept text".into(), None).unwrap_err();
        assert!(
            err.message.contains("couldn't be kept for another try"),
            "{}",
            err.message
        );
        // Best effort: Windows refuses to delete a folder whose database is still open.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A kept record that can't be read shows as a failed set-up with the fixed message (so
    /// the banner and Discard are there), and Discard clears it; a Node clears a stale record.
    #[tokio::test]
    async fn a_damaged_kept_record_shows_as_failed_and_an_active_node_clears_a_stale_one() {
        let base = folder("damaged");
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        state
            .secret_store()
            .set(&pending_id(), &Secret::new("{not json"))
            .unwrap();
        let RoleView::Failed { reason, ends_at } = status(&state).await.unwrap() else {
            panic!("not shown as a failed set-up");
        };
        assert!(reason.contains("Discard it"), "{reason}");
        assert!(!reason.contains("expected"), "no parser text: {reason}");
        assert_eq!(ends_at, None);
        assert_eq!(discard(&state).await.unwrap(), RoleView::NotActive);

        keep_pending(
            &state,
            &Pending {
                licence: "kept text".into(),
                refresh_token: None,
                reason: "stale".into(),
            },
        )
        .unwrap();
        let active = RoleView::Active {
            licence: Status::Missing,
            network: false,
        };
        assert_eq!(with_kept(&state, active.clone()).unwrap(), active);
        assert!(read_pending(&state).unwrap().is_none());
        // Best effort, after the state lets go of its database: Windows won't delete an open file.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Whether the Node listens shows on a computer that holds the role, and nowhere else.
    #[test]
    fn the_role_says_whether_the_node_listens() {
        let off = RoleView::Active {
            licence: Status::Missing,
            network: false,
        };
        let on = RoleView::Active {
            licence: Status::Missing,
            network: true,
        };
        assert_eq!(with_network(off.clone(), true), on);
        assert_eq!(with_network(on.clone(), false), off);
        assert_eq!(with_network(RoleView::NotActive, true), RoleView::NotActive);
    }

    fn paired(name: &str) -> rusqlite::Connection {
        let conn =
            dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", dn_sync::migrations())])
                .unwrap();
        let node = DeviceKeys::generate().unwrap().public();
        let reach = dn_sync::link::Reach {
            address: Some("nas:7443"),
            relay_url: None,
        };
        dn_sync::link::save(&conn, &node, name, reach, 5).unwrap();
        conn
    }

    /// A desktop paired with a Node can't take the role: the refusal names the Node, says
    /// nothing was changed and names the two ways out.
    #[test]
    fn a_desktop_paired_with_a_node_is_refused_and_told_what_to_do() {
        let e = refuse_if_paired(&paired("Home desktop")).unwrap_err();
        assert_eq!(e.code, "node_role_paired");
        for part in [
            "Home desktop",
            "Nothing was changed",
            "Move the Node here",
            "Unpair this device",
            "Forget this Node",
        ] {
            assert!(e.message.contains(part), "{part}: {}", e.message);
        }
    }

    /// Not paired, or paired and then forgotten: nothing in the way.
    #[test]
    fn an_unpaired_desktop_may_take_the_role_and_so_may_one_that_forgot_its_node() {
        let conn = paired("Home desktop");
        assert!(refuse_if_paired(&conn).is_err());
        dn_sync::link::forget(&conn).unwrap();
        refuse_if_paired(&conn).unwrap();
    }

    /// A record whose Node's device entry is gone (stale), or whose id is damaged or made up
    /// (forged), is refused like a live one, with its own words, and Forget clears it.
    #[test]
    fn a_stale_or_forged_group_record_is_refused_and_forgetting_clears_it() {
        let stale = paired("Home desktop");
        stale.execute("DELETE FROM sync_devices", []).unwrap();
        let forged = paired("Home desktop");
        forged
            .execute("UPDATE sync_node_link SET node_id = 'not a device id'", [])
            .unwrap();
        let unknown = paired("Home desktop");
        unknown
            .execute(
                "UPDATE sync_node_link SET node_id = ?1",
                [DeviceKeys::generate().unwrap().id().to_hex()],
            )
            .unwrap();
        for conn in [&stale, &forged, &unknown] {
            let e = refuse_if_paired(conn).unwrap_err();
            assert_eq!(e.code, "node_role_paired");
            assert!(e.message.contains("can't be read"), "{}", e.message);
            assert!(e.message.contains("Nothing was changed"), "{}", e.message);
            dn_sync::link::forget(conn).unwrap();
            refuse_if_paired(conn).unwrap();
        }
    }

    /// The command itself refuses before it makes keys or a Node folder.
    #[test]
    fn activation_on_a_paired_desktop_makes_no_keys_and_no_node_folder() {
        let dir = folder("paired-activate");
        let st = crate::test_host::open_for_tests(&dir.join("db.sqlite3"));
        let node = DeviceKeys::generate().unwrap().public();
        let reach = dn_sync::link::Reach {
            address: Some("nas:7443"),
            relay_url: None,
        };
        dn_sync::link::save(&st.db().unwrap(), &node, "Home desktop", reach, 5).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let e = rt
            .block_on(activate(&st, "not a licence".into()))
            .unwrap_err();
        // Windows refuses earlier, for its own reason; elsewhere it is the pairing.
        assert_eq!(
            e.code,
            if cfg!(windows) {
                "node_role"
            } else {
                "node_role_paired"
            }
        );
        assert!(!dir.join("node").exists());
        // Not even this desktop's pairing keys were made for it.
        assert!(
            st.secret_store()
                .get(&dn_sync::identity::secret_id())
                .unwrap()
                .is_none()
        );
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

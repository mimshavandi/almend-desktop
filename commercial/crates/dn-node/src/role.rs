// SPDX-License-Identifier: Elastic-2.0
//! The Node as a role that a desktop holds (ADR-0025 §1, §9).
//!
//! The Node runtime ships in every desktop app, but a computer holds the role only once Almend Pro
//! or a trial is activated on it. [`activate`] is that step: it checks the licence, then
//! writes the Node's folder (`node.json` naming this computer as the holder, and the licence in
//! the Node's own secret store). The group, the Node's keys and the database are made the
//! first time the Node starts, by [`crate::Node::start_with_models`].
//!
//! **There is one licence check.** [`state`] and [`activate`] use `licence::check` and
//! `licence::add`, the functions the running Node starts with and re-checks every day, so what
//! the app shows and what the Node does can't disagree. Nothing here turns the Node on or off:
//! a lapsed licence leaves it answering status requests only (no jobs, no sync, no pairing),
//! and keeps the role, keys and data. Adding a licence, here or with `dn node licence add`,
//! resumes it with no new pairing.

use crate::config::{self, NodeConfig, SecretsConfig};
use crate::licence;
pub use dn_licence::Status;
use dn_secrets::{SecretStore, server};
use dn_sync::identity::DeviceId;
use std::net::SocketAddr;
use std::path::Path;

/// What a computer's Node folder says about the role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleState {
    /// This computer doesn't hold the role: Almend Pro or a trial hasn't been activated on it.
    NotActive,
    /// It holds the role. `licence` is the licence's state now: `Ended` means it lapsed, and the
    /// role, keys and data are all still here.
    Active {
        holder: Option<DeviceId>,
        licence: Status,
    },
}

/// Where the role stands. Reads the licence the way the Node does and records the time it saw
/// (a clock that went back is refused, not trusted).
pub fn state(data_dir: &Path, env: server::Env<'_>, now: i64) -> Result<RoleState, String> {
    if !NodeConfig::path(data_dir).exists() {
        return Ok(RoleState::NotActive);
    }
    config::check_private_dir(data_dir)?;
    let config = NodeConfig::load(data_dir)?;
    let store = server::open(&config.secrets.choice(), data_dir, env)
        .map_err(|e| format!("couldn't open the secret store: {e}"))?;
    let db = data_dir.join(config::DATABASE_FILE);
    licence::record_first_start(&*store, licence::trusted(), now, &db)?;
    let recorded = licence::newest_recorded_in(&db);
    Ok(RoleState::Active {
        holder: config.holder_id()?,
        licence: licence::check(&*store, licence::trusted(), now, recorded),
    })
}

/// What a computer needs to hold the role.
pub struct Activation<'a> {
    /// The Node's folder, inside the app's data folder.
    pub data_dir: &'a Path,
    /// The Node's name on the devices' lists.
    pub name: String,
    /// This computer's device id: it holds the role, and the group's first entry says so.
    pub holder: DeviceId,
    pub listen: SocketAddr,
    pub time_zone: String,
    pub secrets: SecretsConfig,
}

/// Makes this computer the Node, if `licence_text` is an Almend Pro or trial licence that is in force.
/// Otherwise nothing is created or changed, and the reason says what to do. Doesn't start the
/// Node: it listens, owns mailboxes and runs jobs only once a device is paired or a job is on.
pub fn activate(
    a: &Activation<'_>,
    licence_text: &str,
    env: server::Env<'_>,
    now: i64,
) -> Result<String, String> {
    activate_with(a, licence_text, None, env, now)
}

/// Whether `licence_text` is an Almend Pro or trial licence in force: the same check the Node makes,
/// against a store nothing is kept in, so a licence that won't do leaves no folder and no file behind.
pub fn check_licence(licence_text: &str, now: i64) -> Result<(), String> {
    check_licence_with(licence::trusted(), licence_text, now)
}

/// [`check_licence`] against these issuing keys.
fn check_licence_with(
    keys: &[dn_licence::PublicKey],
    licence_text: &str,
    now: i64,
) -> Result<(), String> {
    licence::add(
        &dn_secrets::MemoryStore::new(),
        keys,
        licence_text,
        now,
        None,
    )
    .map(|_| ())
}

/// [`activate`], also keeping the refresh token that came with the licence. It is one step: when
/// the licence or the token can't be kept, nothing is left, neither the folder nor an entry in
/// the secret store, so a failure never leaves a Node that has a licence but no way to renew it.
pub fn activate_with(
    a: &Activation<'_>,
    licence_text: &str,
    refresh_token: Option<&str>,
    env: server::Env<'_>,
    now: i64,
) -> Result<String, String> {
    if NodeConfig::path(a.data_dir).exists() {
        return Err(
            "This computer already holds the Node role. To change its licence, add the new one \
             instead."
                .into(),
        );
    }
    check_licence(licence_text, now)?;
    // A refresh token that isn't one is refused before anything is made.
    if let Some(token) = refresh_token {
        licence::keep_refresh_token(&dn_secrets::MemoryStore::new(), token)?;
    }
    let config = NodeConfig::new(
        a.name.clone(),
        a.listen,
        a.secrets.clone(),
        a.time_zone.clone(),
    )?
    .with_holder(a.holder);
    config.create(a.data_dir)?;
    let kept = server::open(&config.secrets.choice(), a.data_dir, env)
        .map_err(|e| format!("couldn't open the secret store: {e}"))
        .and_then(|store| {
            let message = keep(&*store, licence_text, now)?;
            if let Some(token) = refresh_token
                && let Err(e) = licence::keep_refresh_token(&*store, token)
            {
                // The licence is in the store: take it back with the rest.
                for id in [
                    licence::licence_id(),
                    licence::seen_id(),
                    licence::refresh_id(),
                ] {
                    let _ = store.delete(&id);
                }
                return Err(e);
            }
            Ok(message)
        });
    if kept.is_err() {
        // A Node folder with no licence kept is no role: take back what was made.
        let _ = std::fs::remove_file(NodeConfig::path(a.data_dir));
        let _ = std::fs::remove_dir(a.data_dir);
    }
    kept
}

/// Keeps the licence in `store`, unless the store already belongs to a Node.
///
/// The system keychain holds one Node under one service name, so a Node that `dn node` set up
/// there (or that an earlier activation left) shares it with this one. Keeping a licence over
/// its licence, and taking its identity and keys, would be two Nodes in one place (ADR-0025
/// §5: one Node runtime per computer). So nothing is written, and the person is told what to do.
fn keep(store: &dyn SecretStore, licence_text: &str, now: i64) -> Result<String, String> {
    for (id, what) in [
        (dn_sync::identity::secret_id(), "its keys"),
        (licence::licence_id(), "its licence"),
        (licence::seen_id(), "its licence check"),
        (server::legacy_keys_on(), "its settings"),
    ] {
        match store.get(&id) {
            Ok(None) => {}
            Ok(Some(_)) => {
                return Err(format!(
                    "This computer's keychain already holds a Node ({what} are in the keychain \
                     under {}). Only one Node can run on a computer, so nothing was changed. If \
                     that is a Node you run with `dn node`, keep using it, or delete it with \
                     `dn node delete-all --data-dir <dir>` first. If it is left over from a \
                     Node you deleted, remove the items under that name in the keychain.",
                    server::NODE_SERVICE
                ));
            }
            Err(e) => return Err(format!("couldn't read the secret store: {e}")),
        }
    }
    licence::add(store, licence::trusted(), licence_text, now, None)
}

fn open_store(
    data_dir: &Path,
    env: server::Env<'_>,
) -> Result<Box<dyn server::ServerStore>, String> {
    config::check_private_dir(data_dir)?;
    let config = NodeConfig::load(data_dir)?;
    server::open(&config.secrets.choice(), data_dir, env)
        .map_err(|e| format!("couldn't open the secret store: {e}"))
}

/// Replaces the licence of the Node this computer holds, through the Node's own check (so a
/// licence that ends earlier than the one in use is refused), and keeps the refresh token
/// that came with it (ADR-0041 §6). A running Node picks it up at its next check.
pub fn replace_licence(
    data_dir: &Path,
    licence_text: &str,
    refresh_token: Option<&str>,
    env: server::Env<'_>,
    now: i64,
) -> Result<String, String> {
    let store = open_store(data_dir, env)?;
    let recorded = licence::newest_recorded_in(&data_dir.join(config::DATABASE_FILE));
    let message = licence::add(&*store, licence::trusted(), licence_text, now, recorded)?;
    if let Some(token) = refresh_token {
        licence::keep_refresh_token(&*store, token)?;
    }
    Ok(message)
}

/// Keeps the refresh token of a licence that was just activated.
pub fn keep_refresh_token(
    data_dir: &Path,
    refresh_token: &str,
    env: server::Env<'_>,
) -> Result<(), String> {
    licence::keep_refresh_token(&*open_store(data_dir, env)?, refresh_token)
}

/// The refresh token, for the Plan screen's subscription page. `None` for a licence without one.
pub fn refresh_token(
    data_dir: &Path,
    env: server::Env<'_>,
) -> Result<Option<dn_secrets::Secret>, String> {
    open_store(data_dir, env)?
        .get(&licence::refresh_id())
        .map_err(|e| format!("the secret store couldn't be read ({e})"))
}

/// What the licence service last said about the subscription.
pub fn subscription(
    data_dir: &Path,
    env: server::Env<'_>,
) -> Result<Option<licence::Subscription>, String> {
    licence::subscription(&*open_store(data_dir, env)?)
}

/// Keeps what a refresh the app made brought (when the Node isn't running to make it).
pub fn apply_refresh(
    data_dir: &Path,
    answer: &licence::RefreshAnswer,
    env: server::Env<'_>,
    now: i64,
) -> Result<String, String> {
    let store = open_store(data_dir, env)?;
    let recorded = licence::newest_recorded_in(&data_dir.join(config::DATABASE_FILE));
    licence::apply_refresh(&*store, licence::trusted(), answer, now, recorded)
}

/// "Delete all local data" for the role: the Node's keys, licence, database and folder.
/// The Node must not be running (the app doesn't start it yet; when it does, it stops it
/// first). Nothing happens when this computer holds no role.
#[cfg(unix)]
pub fn delete_all(data_dir: &Path, env: server::Env<'_>) -> Result<(), String> {
    if !NodeConfig::path(data_dir).exists() {
        return Ok(());
    }
    let report = crate::delete::delete_all(data_dir, env)?;
    if report.folder_removed {
        Ok(())
    } else {
        Err(format!(
            "files in the Node's folder were left: {}",
            report.left.join(", ")
        ))
    }
}

/// The Node engine builds only on Unix for now (#261), so there is no role to delete.
#[cfg(not(unix))]
pub fn delete_all(data_dir: &Path, _env: server::Env<'_>) -> Result<(), String> {
    if NodeConfig::path(data_dir).exists() {
        Err("the Node can't be deleted on this system yet (#261)".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Node, lock, lock_group};
    use dn_licence::Kind;
    use dn_sync::devices::{DeviceKind, DeviceList};
    use dn_sync::identity::DeviceKeys;
    use std::ffi::OsString;
    use std::path::PathBuf;

    /// A folder for one test; `node` inside it doesn't exist until the role is activated.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "dn-role-{tag}-{}-{}",
                std::process::id(),
                dn_store::now_ms()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn node(&self) -> PathBuf {
            self.0.join("node")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    fn now() -> i64 {
        crate::now_secs()
    }

    fn activation(dir: &Path, holder: DeviceId) -> Activation<'_> {
        Activation {
            data_dir: dir,
            name: "My desktop".into(),
            holder,
            listen: "127.0.0.1:0".parse().unwrap(),
            time_zone: "Europe/Berlin".into(),
            secrets: SecretsConfig::InsecurePlaintext,
        }
    }

    fn ended() -> String {
        licence::test_key::file(
            Kind::Pro,
            &[dn_licence::NODE],
            now() - 10 * 86_400,
            Some(now() - 86_400),
        )
    }

    fn lapse(dir: &Path) {
        let store = server::open(&SecretsConfig::InsecurePlaintext.choice(), dir, &no_env).unwrap();
        store
            .set(&licence::licence_id(), &dn_secrets::Secret::new(ended()))
            .unwrap();
    }

    fn members(dir: &Path) -> Vec<String> {
        let conn = dn_store::open(
            &dir.join(config::DATABASE_FILE),
            &[dn_store::MigrationSet::new("sync", dn_sync::migrations())],
        )
        .unwrap();
        let mut names: Vec<_> = DeviceList::members(&conn)
            .unwrap()
            .into_iter()
            .map(|d| d.name)
            .collect();
        names.sort();
        names
    }

    /// No Node without Almend Pro: a file that is no licence, one that ended and one for something
    /// else all leave no Node folder, and nothing starts without one.
    #[tokio::test]
    async fn there_is_no_node_without_pro() {
        let holder = DeviceKeys::generate().unwrap().id();
        let other = licence::test_key::file(Kind::Pro, &["something-else"], 1_000_000_000, None);
        for (what, text) in [
            ("junk", "not a licence".to_owned()),
            ("an ended licence", ended()),
            ("another product's licence", other),
        ] {
            let dir = Dir::new("nopro");
            let err =
                activate(&activation(&dir.node(), holder), &text, &no_env, now()).expect_err(what);
            assert!(err.contains("Nothing was changed"), "{what}: {err}");
            assert!(!dir.node().exists(), "{what}: a folder was made");
            assert_eq!(state(&dir.node(), &no_env, now()), Ok(RoleState::NotActive));
            let started = Node::start(&dir.node(), Vec::new(), &no_env).await;
            assert!(started.is_err(), "{what}: a Node started with no role");
        }
    }

    /// Activation makes this computer the holder, once: the group's first entry says so, and
    /// the Node's identity isn't the computer's own device identity.
    #[tokio::test]
    async fn activation_makes_this_computer_the_holder() {
        let dir = Dir::new("holder");
        let device = DeviceKeys::generate().unwrap();
        let path = dir.node();
        let a = activation(&path, device.id());
        activate(&a, &licence::test_key::pro(), &no_env, now()).unwrap();
        let RoleState::Active { holder, licence } = state(&dir.node(), &no_env, now()).unwrap()
        else {
            panic!("not active");
        };
        assert_eq!(holder, Some(device.id()));
        assert!(matches!(licence, Status::Valid { .. }), "{licence:?}");
        // A second activation changes nothing.
        let err = activate(&a, &licence::test_key::pro(), &no_env, now()).unwrap_err();
        assert!(err.contains("already holds the Node role"), "{err}");

        let node = Node::start(&dir.node(), Vec::new(), &no_env).await.unwrap();
        let group = lock_group(&node.group);
        assert_eq!(group.chain().holder(), Some(device.id()));
        assert_ne!(node.keys.id(), device.id());
    }

    /// If the licence can't be kept, the role isn't made.
    #[test]
    fn a_licence_that_cant_be_kept_leaves_no_role() {
        let dir = Dir::new("unkept");
        let holder = DeviceKeys::generate().unwrap().id();
        let path = dir.node();
        let mut a = activation(&path, holder);
        // The Node's key file is a folder, so nothing can be written to the secret store.
        a.secrets = SecretsConfig::KeyFile {
            path: dir.0.clone(),
        };
        assert!(activate(&a, &licence::test_key::pro(), &no_env, now()).is_err());
        assert!(!NodeConfig::path(&dir.node()).exists());
        assert_eq!(state(&dir.node(), &no_env, now()), Ok(RoleState::NotActive));
    }

    /// The licence and its refresh token are kept in one step: both are there afterwards, and
    /// a token that isn't one leaves nothing behind (no folder, no licence in the store).
    #[test]
    fn the_licence_and_its_refresh_token_are_kept_in_one_step() {
        let holder = DeviceKeys::generate().unwrap().id();
        let good = "ab".repeat(32);

        let dir = Dir::new("withtoken");
        let path = dir.node();
        let a = activation(&path, holder);
        activate_with(&a, &licence::test_key::pro(), Some(&good), &no_env, now()).unwrap();
        let store = server::open(
            &SecretsConfig::InsecurePlaintext.choice(),
            &dir.node(),
            &no_env,
        )
        .unwrap();
        assert!(store.get(&licence::licence_id()).unwrap().is_some());
        assert_eq!(
            store.get(&licence::refresh_id()).unwrap().unwrap().expose(),
            good
        );

        for bad in ["short", &"zz".repeat(32)] {
            let dir = Dir::new("badtoken");
            let path = dir.node();
            let a = activation(&path, holder);
            let err = activate_with(&a, &licence::test_key::pro(), Some(bad), &no_env, now())
                .unwrap_err();
            assert!(err.contains("refresh token"), "{err}");
            assert!(!dir.node().exists(), "a folder was made for a bad token");
            assert_eq!(state(&dir.node(), &no_env, now()), Ok(RoleState::NotActive));
        }
    }

    /// A lapse keeps the role, the keys, the paired devices and the data, and a new licence
    /// resumes it: no new pairing, nothing re-created.
    #[tokio::test]
    async fn a_lapse_keeps_the_role_and_renewing_resumes_it() {
        let dir = Dir::new("lapse");
        let device = DeviceKeys::generate().unwrap();
        activate(
            &activation(&dir.node(), device.id()),
            &licence::test_key::pro(),
            &no_env,
            now(),
        )
        .unwrap();
        // The first start makes the group; a laptop is paired with it.
        let (group_id, node_id) = {
            let node = Node::start(&dir.node(), Vec::new(), &no_env).await.unwrap();
            let laptop = DeviceKeys::generate().unwrap();
            let conn = lock(&node.db);
            DeviceList::add(
                &conn,
                &laptop.public(),
                "Laptop",
                DeviceKind::Desktop,
                None,
                1,
            )
            .unwrap();
            lock_group(&node.group)
                .add(
                    &conn,
                    &*node.secrets,
                    &node.keys,
                    &laptop.public(),
                    "Laptop",
                    DeviceKind::Desktop,
                    None,
                )
                .unwrap();
            (lock_group(&node.group).chain().group(), node.keys.id())
        };
        let before = members(&dir.node());
        assert_eq!(before, ["Laptop", "My desktop"]);

        lapse(&dir.node());
        let RoleState::Active { licence, holder } = state(&dir.node(), &no_env, now()).unwrap()
        else {
            panic!("the role went away with the licence");
        };
        assert!(matches!(licence, Status::Ended { .. }), "{licence:?}");
        assert_eq!(holder, Some(device.id()));
        // It still starts, in the state that answers and does nothing else, with everything
        // it had.
        {
            let node = Node::start(&dir.node(), Vec::new(), &no_env).await.unwrap();
            assert!(
                node.licence.refusal().is_some(),
                "a lapsed Node must refuse work"
            );
            assert_eq!(lock_group(&node.group).chain().group(), group_id);
            assert_eq!(node.keys.id(), node_id);
        }
        assert_eq!(members(&dir.node()), before, "nothing was deleted");

        // Renewing: the same licence check the Node makes at start.
        let store = server::open(
            &SecretsConfig::InsecurePlaintext.choice(),
            &dir.node(),
            &no_env,
        )
        .unwrap();
        let recorded = licence::newest_recorded_in(&dir.node().join(config::DATABASE_FILE));
        licence::add(
            &*store,
            licence::trusted(),
            &licence::test_key::pro(),
            now(),
            recorded,
        )
        .unwrap();
        assert!(matches!(
            state(&dir.node(), &no_env, now()).unwrap(),
            RoleState::Active {
                licence: Status::Valid { .. },
                ..
            }
        ));
        let node = Node::start(&dir.node(), Vec::new(), &no_env).await.unwrap();
        assert!(
            node.licence.refusal().is_none(),
            "a renewed Node works again"
        );
        assert_eq!(lock_group(&node.group).chain().group(), group_id);
        assert_eq!(node.keys.id(), node_id);
        drop(node);
        assert_eq!(members(&dir.node()), before, "no new pairing was needed");
    }

    /// One Node per computer: a keychain that already holds a Node (set up by `dn node`, or left
    /// by an earlier activation) is refused, and its licence, keys and settings are not touched.
    #[test]
    fn a_keychain_that_already_holds_a_node_is_refused_and_left_alone() {
        use dn_secrets::{MemoryStore, Secret};
        let items = [
            ("its keys", dn_sync::identity::secret_id()),
            ("its licence", licence::licence_id()),
            ("its licence check", licence::seen_id()),
            ("its settings", server::legacy_keys_on()),
        ];
        for (what, id) in items {
            let store = MemoryStore::new();
            store.set(&id, &Secret::new("theirs".to_owned())).unwrap();
            let err = keep(&store, &licence::test_key::pro(), now()).unwrap_err();
            assert!(err.contains(what), "{what}: {err}");
            assert!(err.contains("Only one Node can run on a computer"), "{err}");
            assert!(err.contains("dn node delete-all"), "{err}");
            assert_eq!(
                store.get(&id).unwrap().unwrap().expose(),
                "theirs",
                "{what}: it was overwritten"
            );
            // Nothing else was written either.
            let others = [
                dn_sync::identity::secret_id(),
                licence::licence_id(),
                licence::seen_id(),
                server::legacy_keys_on(),
            ];
            let written = others
                .iter()
                .filter(|o| **o != id && store.get(o).unwrap().is_some())
                .count();
            assert_eq!(written, 0, "{what}: something was written");
        }
        // An empty keychain takes the licence.
        let store = MemoryStore::new();
        keep(&store, &licence::test_key::pro(), now()).unwrap();
        assert!(store.get(&licence::licence_id()).unwrap().is_some());
    }

    /// The app reading the role's state is a first start for a Node that never ran: a licence
    /// kept without the record (an activation from before adding wrote it) gets one. Once the
    /// Node has a database, a missing record holds the licence until a refresh.
    #[tokio::test]
    async fn the_role_state_gives_a_never_run_node_its_record() {
        let dir = Dir::new("firststart");
        let holder = DeviceKeys::generate().unwrap().id();
        activate(
            &activation(&dir.node(), holder),
            &licence::test_key::pro(),
            &no_env,
            now(),
        )
        .unwrap();
        // Opened afresh each time: the file store reads its file when it is opened.
        let store = || {
            server::open(
                &SecretsConfig::InsecurePlaintext.choice(),
                &dir.node(),
                &no_env,
            )
            .unwrap()
        };
        store().delete(&licence::seen_id()).unwrap();
        let RoleState::Active {
            licence: status, ..
        } = state(&dir.node(), &no_env, now()).unwrap()
        else {
            panic!("not active");
        };
        assert!(status.allows_use(), "{status:?}");
        assert!(store().get(&licence::seen_id()).unwrap().is_some());

        store().delete(&licence::seen_id()).unwrap();
        std::fs::write(dir.node().join(config::DATABASE_FILE), b"").unwrap();
        let RoleState::Active {
            licence: status, ..
        } = state(&dir.node(), &no_env, now()).unwrap()
        else {
            panic!("not active");
        };
        assert_eq!(
            status,
            Status::Unusable {
                reason: licence::UNTRUSTED_CLOCK.into()
            }
        );
    }

    /// Delete all: the role's keys, files and folder go; with no role it does nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn delete_all_removes_the_role_its_keys_and_its_folder() {
        let dir = Dir::new("delete");
        delete_all(&dir.node(), &no_env).unwrap();
        let device = DeviceKeys::generate().unwrap();
        let path = dir.node();
        activate(
            &activation(&path, device.id()),
            &licence::test_key::pro(),
            &no_env,
            now(),
        )
        .unwrap();
        // The first start makes the Node's own keys, group and database.
        drop(Node::start(&path, Vec::new(), &no_env).await.unwrap());
        assert!(path.join(config::DATABASE_FILE).exists());
        delete_all(&path, &no_env).unwrap();
        assert!(!path.exists(), "the folder is gone");
        assert_eq!(state(&path, &no_env, now()), Ok(RoleState::NotActive));
        // And the computer can take the role again.
        activate(
            &activation(&path, device.id()),
            &licence::test_key::pro(),
            &no_env,
            now(),
        )
        .unwrap();
    }

    /// A signed licence that has ended is refused with the reason, and one in force passes.
    #[test]
    fn a_signed_licence_that_has_ended_is_refused_and_one_in_force_passes() {
        let keys = licence::test_key::keys();
        let now = 2_000_000_000;
        let ended = licence::test_key::file(
            dn_licence::Kind::Pro,
            &[dn_licence::NODE],
            1_000_000_000,
            Some(now - 86_400),
        );
        let err = check_licence_with(keys, &ended, now).unwrap_err();
        assert!(!err.is_empty());
        check_licence_with(keys, &licence::test_key::pro(), now).unwrap();
    }
}

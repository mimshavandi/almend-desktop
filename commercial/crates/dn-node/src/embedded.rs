// SPDX-License-Identifier: Elastic-2.0
//! The Node running inside a desktop app (ADR-0025 §1, A1).
//!
//! A computer that holds the role has the Node's folder but, until it has a reason to, no
//! running Node: nothing listens on the network, no mailbox is owned, no job runs. The app
//! starts the Node through [`Embedded`] when a device is first paired from this computer (or
//! at launch, when devices are already paired), and stops it when the app closes or the role
//! is deleted. Nothing is kept running behind the person's back: the Node runs only while the
//! app is open (ADR-0025 §1).
//!
//! [`Embedded`] holds one Node at most. Starting is a no-op while one runs; a Node that
//! stopped by itself (it failed after starting) is reported once, with its reason, and the
//! next start makes a new one.

use crate::Node;
use crate::addons::BackgroundModels;
use crate::config;
use dn_plugin_api::Plugin;
use dn_secrets::server;
use dn_sync::devices::{DeviceKind, DeviceList};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{Mutex, Notify};
use tokio::task::JoinHandle;

/// How long stopping waits for the Node to finish before it lets go of the task.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

struct Running {
    stop: Arc<Notify>,
    task: JoinHandle<Result<(), String>>,
}

/// The Node of this app, if it runs.
#[derive(Default)]
pub struct Embedded {
    slot: Mutex<Option<Running>>,
    /// Set while the Node's data is being deleted: nothing starts until it is lifted.
    blocked: std::sync::atomic::AtomicBool,
}

impl Embedded {
    /// Starts the Node whose folder is `data_dir`, unless one already runs. Fails with the
    /// reason (a missing role, a locked secret store, a port in use); nothing is replaced
    /// or fallen back to, and a failed start leaves nothing running.
    pub async fn start(
        &self,
        data_dir: &Path,
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        env: server::Env<'_>,
        addons: Vec<Arc<dyn Plugin>>,
        models: &dyn BackgroundModels,
    ) -> Result<(), String> {
        #[cfg(unix)]
        check_socket_path(data_dir)?;
        let mut slot = self.slot.lock().await;
        // Checked under the lock a stop takes, so a start that was already past it is stopped
        // by `block` and a later one is refused.
        if self.blocked.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("the Node's data is being deleted".into());
        }
        if let Some(running) = slot.as_ref()
            && !running.task.is_finished()
        {
            return Ok(());
        }
        // A Node that ended by itself: say why once, then make a new one.
        if let Some(done) = slot.take()
            && let Ok(Err(reason)) = done.task.await
        {
            eprintln!("dn node: the Node stopped: {reason}");
        }
        let node = Node::start_with_models(data_dir, vars, env, addons, models).await?;
        let stop = Arc::new(Notify::new());
        let task = tokio::spawn(node.serve(stop.clone()));
        *slot = Some(Running { stop, task });
        Ok(())
    }

    /// Stops the Node and refuses every start until [`Embedded::allow`]: for Delete all, so
    /// a start that was already on its way can't run on a folder that is being deleted.
    pub async fn block(&self) {
        self.blocked
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.stop().await;
    }

    /// Lets the Node start again (the deletion is over).
    pub fn allow(&self) {
        self.blocked
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether a Node is listening now.
    pub async fn is_on(&self) -> bool {
        self.slot
            .lock()
            .await
            .as_ref()
            .is_some_and(|r| !r.task.is_finished())
    }

    /// Stops the Node unless a device is paired with it: a Node nobody is paired with listens
    /// only while a pairing is open. When the device list can't be read it stops too, and
    /// says why.
    pub async fn stop_unless_paired(&self, data_dir: &Path) {
        let dir = data_dir.to_path_buf();
        self.stop_unless(move || has_paired_devices(&dir)).await;
    }

    /// [`Embedded::stop_unless_paired`] with the way to read it: the read blocks (SQLite), so it
    /// runs off the async threads; a read that fails counts as nobody.
    async fn stop_unless(&self, paired: impl FnOnce() -> Result<bool, String> + Send + 'static) {
        let paired = match tokio::task::spawn_blocking(paired).await {
            Ok(Ok(paired)) => paired,
            Ok(Err(e)) => {
                eprintln!(
                    "dn node: stopping the Node, whether a device is paired can't be read: {e}"
                );
                false
            }
            Err(e) => {
                eprintln!(
                    "dn node: stopping the Node, whether a device is paired wasn't read: {e}"
                );
                false
            }
        };
        if !paired {
            self.stop().await;
        }
    }

    /// Stops the Node and waits for it to let go of its port, its control socket and its
    /// database. Does nothing when none runs.
    pub async fn stop(&self) {
        let Some(running) = self.slot.lock().await.take() else {
            return;
        };
        running.stop.notify_one();
        let mut task = running.task;
        if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
            task.abort();
        }
    }
}

/// The longest control-socket path the system takes (macOS's `sun_path` is 104 bytes, with the
/// end mark).
#[cfg(unix)]
const SOCKET_PATH_MAX: usize = 103;

/// The Node's control socket lives in its folder, and a socket path has a length limit: a
/// folder deeper than that says so, instead of the system's "path must be shorter".
#[cfg(unix)]
fn check_socket_path(data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join(crate::control::SOCKET_FILE);
    let len = path.as_os_str().len();
    if len > SOCKET_PATH_MAX {
        return Err(format!(
            "the Node's folder is too deep for its control socket ({len} characters, at most \
             {SOCKET_PATH_MAX}): {}. Keep Almend's data in a shorter path (ALMEND_DATA_DIR)",
            path.display()
        ));
    }
    Ok(())
}

/// Whether the Node in `data_dir` has a device paired with it (anything but the Node
/// itself): the reason to start it when the app opens. A Node that has never started has no
/// database and so none.
pub fn has_paired_devices(data_dir: &Path) -> Result<bool, String> {
    let db = data_dir.join(config::DATABASE_FILE);
    if !db.exists() {
        return Ok(false);
    }
    let conn =
        dn_store::open_connection(&db).map_err(|e| format!("couldn't read the Node: {e}"))?;
    let members = DeviceList::members(&conn)
        .map_err(|e| format!("couldn't read the Node's device list: {e}"))?;
    Ok(members.iter().any(|d| d.kind != DeviceKind::Node))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::addons::NoModels;
    use crate::config::SecretsConfig;
    use crate::licence;
    use crate::role::{Activation, activate};
    use dn_sync::identity::DeviceKeys;

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    fn folder() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "ae-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn make_node(base: &Path) -> std::path::PathBuf {
        let dir = base.join("node");
        let holder = DeviceKeys::generate().unwrap().id();
        let a = Activation {
            data_dir: &dir,
            name: "My desktop".into(),
            holder,
            listen: "127.0.0.1:0".parse().unwrap(),
            time_zone: "Europe/Berlin".into(),
            secrets: SecretsConfig::InsecurePlaintext,
        };
        activate(&a, &licence::test_key::pro(), &no_env, crate::now_secs()).unwrap();
        dir
    }

    async fn start(e: &Embedded, dir: &Path) -> Result<(), String> {
        e.start(dir, Vec::new(), &no_env, Vec::new(), &NoModels)
            .await
    }

    /// Nothing runs until asked; starting twice makes one Node; stopping lets go of the
    /// control socket and the Node starts again afterwards.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_node_runs_only_between_start_and_stop() {
        let base = folder();
        let dir = make_node(&base);
        let e = Embedded::default();
        assert!(!e.is_on().await);
        assert!(!has_paired_devices(&dir).unwrap());

        start(&e, &dir).await.unwrap();
        assert!(e.is_on().await);
        assert!(dir.join(crate::control::SOCKET_FILE).exists());
        start(&e, &dir).await.unwrap();
        assert!(e.is_on().await);
        // Started once: its own entry only, nobody paired.
        assert!(!has_paired_devices(&dir).unwrap());

        e.stop().await;
        assert!(!e.is_on().await);
        start(&e, &dir).await.unwrap();
        assert!(e.is_on().await);
        let t1 = std::time::Instant::now();
        e.stop().await;
        // Stopping right after starting doesn't wait out the limit (a lost stop signal did).
        assert!(t1.elapsed() < STOP_WAIT / 2, "{:?}", t1.elapsed());
        e.stop().await;
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A device paired with the Node is what makes the app start it when it opens; the Node's
    /// own entry is not. A database that can't be read is an error, not "nobody".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_paired_device_is_the_reason_to_start_the_node() {
        let base = folder();
        let dir = make_node(&base);
        let e = Embedded::default();
        // Starting makes the Node's database; stopping lets go of it.
        start(&e, &dir).await.unwrap();
        e.stop().await;
        assert!(!has_paired_devices(&dir).unwrap());

        let db = dir.join(config::DATABASE_FILE);
        {
            let conn = dn_store::open_connection(&db).unwrap();
            let phone = DeviceKeys::generate().unwrap().public();
            DeviceList::add(&conn, &phone, "Phone", DeviceKind::Phone, None, 1).unwrap();
        }
        assert!(has_paired_devices(&dir).unwrap());

        for extra in ["-wal", "-shm"] {
            let mut name = db.clone().into_os_string();
            name.push(extra);
            let _ = std::fs::remove_file(name);
        }
        std::fs::write(
            &db,
            b"this is not a database, and it is long enough to have a header",
        )
        .unwrap();
        let err = has_paired_devices(&dir).unwrap_err();
        assert!(err.contains("couldn't read the Node"), "{err}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// With nobody paired, ending a pairing stops the Node; once a device is paired it stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_node_nobody_is_paired_with_stops_when_its_pairing_ends() {
        let base = folder();
        let dir = make_node(&base);
        let e = Embedded::default();
        start(&e, &dir).await.unwrap();
        assert!(e.is_on().await);
        e.stop_unless_paired(&dir).await;
        assert!(!e.is_on().await);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A Node is stopped when whether a device is paired can't be read: failing closed, and
    /// a paired one is left running.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_error_stops_the_node_and_a_paired_device_keeps_it() {
        let base = folder();
        let dir = make_node(&base);
        let e = Embedded::default();
        start(&e, &dir).await.unwrap();
        e.stop_unless(|| Ok(true)).await;
        assert!(e.is_on().await, "a paired device keeps the Node on");
        e.stop_unless(|| Err("the database is locked".into())).await;
        assert!(!e.is_on().await, "a read error stops it");
        start(&e, &dir).await.unwrap();
        e.stop_unless(|| panic!("the read itself failed")).await;
        assert!(!e.is_on().await, "a read that panics stops it too");
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A folder with no role can't start a Node, and says so.
    #[tokio::test]
    async fn a_folder_with_no_role_starts_nothing() {
        let base = folder();
        let e = Embedded::default();
        let err = start(&e, &base.join("node")).await.unwrap_err();
        assert!(!err.is_empty());
        assert!(!e.is_on().await);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Stopping ends the connections already accepted: a client that is mid-handshake is cut,
    /// so nothing of the Node keeps the database or the keys after stop.
    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_ends_the_connections_already_accepted() {
        use tokio::io::AsyncReadExt;
        let base = folder();
        let dir = make_node(&base);
        // The Node listens on a port of its own choosing: find it from its config file.
        let mut config = crate::config::NodeConfig::load(&dir).unwrap();
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        config.listen = format!("127.0.0.1:{port}").parse().unwrap();
        config.replace(&dir).unwrap();
        let e = Embedded::default();
        start(&e, &dir).await.unwrap();
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        // Let the Node accept it and wait for the handshake.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        e.stop().await;
        let mut buf = [0u8; 64];
        let ended = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                match client.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        })
        .await;
        assert!(ended.is_ok(), "a connection outlived the Node");
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// While the Node's data is being deleted nothing starts, whether it was asked before or
    /// after; once the deletion is over it starts again.
    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_starts_while_the_data_is_being_deleted() {
        let base = folder();
        let dir = make_node(&base);
        let e = Embedded::default();
        start(&e, &dir).await.unwrap();
        e.block().await;
        assert!(!e.is_on().await);
        let err = start(&e, &dir).await.unwrap_err();
        assert!(err.contains("being deleted"), "{err}");
        assert!(!e.is_on().await);
        e.allow();
        start(&e, &dir).await.unwrap();
        assert!(e.is_on().await);
        e.stop().await;
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A folder too deep for the control socket is refused with a reason that names the limit.
    #[tokio::test]
    async fn a_folder_too_deep_for_the_control_socket_is_said_before_anything_starts() {
        let deep = Path::new("/tmp").join("d".repeat(95)).join("node");
        let e = Embedded::default();
        let err = start(&e, &deep).await.unwrap_err();
        assert!(err.contains("too deep"), "{err}");
        assert!(err.contains("103"), "{err}");
        assert!(!e.is_on().await);
    }
}

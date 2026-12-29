// SPDX-License-Identifier: Elastic-2.0
//! `dn node`: the command line of the Almend Node (ADR-0014). The Node itself, shared with the
//! desktop app, is the `dn-node` crate; this holds the subcommands and the Background model
//! the `dn` binary loads with llama.cpp (ADR-0001, amended for `dn-node`). Choosing and
//! loading a model is checked as `dn run` checks it: `dn` hands its checks over as
//! [`CliModels`].

mod background;

use clap::Subcommand;
use dn_node::config::{self, NodeConfig, Reach, SecretsConfig};
use dn_node::{Node, zone};
#[cfg(unix)]
use dn_node::{control, delete};
use dn_plugin_api::{BoxFuture, Plugin};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Notify;

/// Why a checked model couldn't be made ready to load.
#[derive(Debug)]
pub enum PrepareError {
    /// The model check failed.
    Check(String),
    /// The file couldn't be read, or doesn't fit in this machine's memory.
    Options(String),
    /// The file changed while it was checked.
    Confirm(String),
}

/// `dn`'s model handling, as `dn node` loads the Background model unattended.
pub trait ModelLoader: Send + Sync + 'static {
    /// A downloaded catalogue id or a GGUF path, resolved as `dn run --model` does.
    fn resolve(&self, model: &str) -> Result<PathBuf, String>;
    /// The model check on this computer only (never the Hub), then the load options the fit
    /// estimator picks for this machine, confirmed against the check.
    fn prepare_load<'a>(
        &'a self,
        path: &'a Path,
        accept_warnings: bool,
    ) -> BoxFuture<'a, Result<dn_inference::LoadOptions, PrepareError>>;
}

/// `dn`'s model handling, as `dn node model` chooses a model.
pub trait CliModels: ModelLoader {
    /// What the person accepts from the model check (`dn run`'s flags).
    type Accept: clap::Args + Clone + std::fmt::Debug + Send + Sync;
    /// The person accepts the check's warnings.
    fn accepts_warnings(accept: &Self::Accept) -> bool;
    /// `dn run`'s model check, Hub included.
    fn check<'a>(
        &'a self,
        path: &'a Path,
        accept: &'a Self::Accept,
    ) -> BoxFuture<'a, Result<(), String>>;
}

#[derive(Subcommand)]
pub enum NodeCmd<A: clap::Args> {
    /// Set up a Node in a data folder: its name, address, secret store and time offset.
    Init {
        /// The Node's data folder (created owner-only).
        #[arg(long)]
        data_dir: PathBuf,
        /// The Node's name on your devices.
        #[arg(long)]
        name: String,
        /// Address to accept devices on. Unless --reachable-from-outside is given, only
        /// devices on the local network (private, link-local and loopback addresses) may
        /// connect, whatever this address is.
        #[arg(long, default_value = dn_node::config::DEFAULT_LISTEN)]
        listen: SocketAddr,
        /// Accept connections from any address, not only the local network: for a VPN or
        /// overlay, a forwarded port or a proxy that passes TLS through. Anyone who can
        /// reach the port can try to connect; only paired devices get in.
        #[arg(long)]
        reachable_from_outside: bool,
        /// Where secrets live: keychain, systemd-credential:<name>, container-secret:<name>,
        /// key-file:<path>, passphrase or insecure-plaintext (test setups only).
        #[arg(long)]
        secrets: String,
        /// The time zone for jobs at a time of day, an IANA name such as Europe/Berlin.
        /// Defaults to this system's time zone.
        #[arg(long)]
        time_zone: Option<String>,
    },
    /// Run the Node in the foreground, as its service manager starts it.
    Run {
        #[arg(long)]
        data_dir: PathBuf,
    },
    /// Pair a device with the running Node: shows a one-time link, then asks you to
    /// compare the check numbers with the device.
    Pair {
        #[arg(long)]
        data_dir: PathBuf,
        /// The address devices use to reach this Node (`host:port`). Defaults to the
        /// listen address when that is a specific address.
        #[arg(long)]
        address: Option<String>,
        /// Pair through this Relay (an https address) instead of the Node's own address,
        /// for a device that can't reach the Node directly, such as a Node on a rented
        /// server. The link works once, for ten minutes.
        #[arg(long)]
        relay: Option<String>,
    },
    /// List the devices paired with the running Node, with their ids.
    Devices {
        #[arg(long)]
        data_dir: PathBuf,
    },
    /// Remove a paired device from the running Node. It can't connect or sync again, and
    /// the other devices get new keys. Its own copy of your data stays on it.
    RemoveDevice {
        #[arg(long)]
        data_dir: PathBuf,
        /// The device's id, from `dn node devices`.
        id: String,
    },
    /// Delete this Node and everything on it: its keys, database and settings. Stop the
    /// Node first. Paired devices keep their own copies.
    DeleteAll {
        #[arg(long)]
        data_dir: PathBuf,
        /// The Node's name, to confirm without being asked.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Make a new key for the Node's synced records, re-seal them with it, then delete the
    /// old key. The Node keeps running and syncing meanwhile.
    RotateRecordsKey {
        #[arg(long)]
        data_dir: PathBuf,
    },
    /// The Node's Almend Pro or trial licence, checked offline. Only `refresh`, and the Node's
    /// own refresh of a paid licence in its last 30 days, reach the licence service.
    Licence {
        #[command(subcommand)]
        cmd: LicenceCmd,
    },
    /// Choose the model add-ons use on this Node (a catalogue id or a GGUF path, as for
    /// `dn run --model`). Takes effect when the Node starts.
    Model {
        #[arg(long)]
        data_dir: PathBuf,
        #[command(subcommand)]
        slot: ModelSlotCmd<A>,
    },
}

#[derive(Subcommand, Debug)]
pub enum LicenceCmd {
    /// Check a licence file and keep it in the Node's secret store. A running Node uses it
    /// at once.
    Add {
        #[arg(long)]
        data_dir: PathBuf,
        /// The licence file you got.
        file: PathBuf,
    },
    /// Fetch a paid licence's renewal from the licence service now. The Node also does this
    /// by itself once a day in the licence's last 30 days, sending only its refresh token.
    Refresh {
        #[arg(long)]
        data_dir: PathBuf,
    },
}

/// The add-on model slots a Node has (#641).
#[derive(Subcommand)]
pub enum ModelSlotCmd<A: clap::Args> {
    /// The Background model: background jobs such as a morning brief.
    Background {
        /// A downloaded catalogue id or a GGUF path. Left out, shows the one set.
        model: Option<String>,
        /// Remove it: add-ons asking for it then fail with that reason.
        #[arg(long, conflicts_with = "model")]
        clear: bool,
        #[command(flatten)]
        accept: A,
    },
}

pub async fn command<M: CliModels>(
    cmd: NodeCmd<M::Accept>,
    addons: Vec<Arc<dyn Plugin>>,
    models: Arc<M>,
) -> Result<(), String> {
    match cmd {
        NodeCmd::Init {
            data_dir,
            name,
            listen,
            reachable_from_outside,
            secrets,
            time_zone,
        } => {
            let time_zone = match time_zone {
                Some(z) => z,
                None => zone::system_name(&|k| std::env::var_os(k), Path::new("/etc/localtime"))?,
            };
            let mut config =
                NodeConfig::new(name, listen, SecretsConfig::parse(&secrets)?, time_zone)?;
            if reachable_from_outside {
                config.reach = Reach::Outside;
                eprintln!(
                    "dn node: this Node accepts connections from any address. Anyone who can \
                     reach port {} can try to connect; only paired devices get in.",
                    listen.port()
                );
            }
            config.create(&data_dir)?;
            eprintln!(
                "Node set up in {}. Start it with `dn node run --data-dir {}`.",
                data_dir.display(),
                data_dir.display()
            );
            Ok(())
        }
        NodeCmd::Run { data_dir } => {
            let node = Node::start_with_models(
                &data_dir,
                std::env::vars_os(),
                &|k| std::env::var_os(k),
                addons,
                &background::Llama(models.clone()),
            )
            .await?;
            let stop = Arc::new(Notify::new());
            let on_signal = {
                let stop = stop.clone();
                async move {
                    shutdown_signal().await;
                    eprintln!("dn node: stopping");
                    stop.notify_waiters();
                }
            };
            tokio::spawn(on_signal);
            node.serve(stop).await
        }
        NodeCmd::Pair {
            data_dir,
            address,
            relay,
        } => pair_command(&data_dir, address, relay).await,
        NodeCmd::Devices { data_dir } => devices_command(&data_dir).await,
        NodeCmd::RemoveDevice { data_dir, id } => remove_command(&data_dir, &id).await,
        NodeCmd::DeleteAll { data_dir, confirm } => delete_all_command(&data_dir, confirm).await,
        NodeCmd::Licence {
            cmd: LicenceCmd::Add { data_dir, file },
        } => dn_node::licence_add_command(&data_dir, &file).await,
        NodeCmd::Licence {
            cmd: LicenceCmd::Refresh { data_dir },
        } => dn_node::licence_refresh_command(&data_dir).await,
        NodeCmd::Model {
            data_dir,
            slot:
                ModelSlotCmd::Background {
                    model,
                    clear,
                    accept,
                },
        } => {
            let mut config = NodeConfig::load(&data_dir)?;
            if clear {
                config::check_private_dir(&data_dir)?;
                config.addon_models.background = None;
                config.addon_models.background_checked = None;
                config.replace(&data_dir)?;
                eprintln!(
                    "No Background model now: add-ons asking for it fail with that reason \
                     when the Node starts again."
                );
            } else if let Some(m) = model {
                config::check_private_dir(&data_dir)?;
                // Checked like `dn run`: it's there, and the model check passes. Kept as the
                // catalogue id it matched, or as the file's absolute path, so it doesn't
                // depend on the folder the command ran in.
                let path = models.resolve(&m)?;
                models.check(&path, &accept).await?;
                // The files as checked, every part of a split model: the Node loads them
                // only if each still has its hash.
                let (sha256, parts_sha256) = background::hash_model(&path).await?;
                let stored = if !std::path::Path::new(&m).is_file()
                    && dn_models::Catalog::builtin().get(&m).is_some()
                {
                    m.clone()
                } else {
                    std::fs::canonicalize(&path)
                        .map_err(|e| format!("couldn't read {}: {e}", path.display()))?
                        .to_string_lossy()
                        .into_owned()
                };
                let m = stored;
                config.addon_models.background = Some(m.clone());
                config.addon_models.background_checked = Some(config::CheckedModel {
                    sha256,
                    parts_sha256,
                    accept_warnings: M::accepts_warnings(&accept),
                });
                config.replace(&data_dir)?;
                eprintln!(
                    "Add-ons on this Node use {m} as their Background model once it starts again."
                );
            } else {
                match &config.addon_models.background {
                    Some(m) => println!("{m}"),
                    None => eprintln!("This Node has no Background model."),
                }
            }
            Ok(())
        }
        #[cfg(unix)]
        NodeCmd::RotateRecordsKey { data_dir } => {
            let key = control::client_rotate(&data_dir, |text| eprintln!("{text}")).await?;
            eprintln!(
                "Done: the synced records are sealed with key {key}, and the old key is deleted. \
                 A backup of the database from before still opens with the old key, if a copy of \
                 the secret store from then was kept."
            );
            Ok(())
        }
        #[cfg(not(unix))]
        NodeCmd::RotateRecordsKey { .. } => Err(
            "rotating the records key needs the Node's control channel, which Windows \
                 doesn't have yet (#261)"
                .into(),
        ),
    }
}

#[cfg(unix)]
async fn devices_command(data_dir: &Path) -> Result<(), String> {
    match control::client_request(data_dir, &control::Request::Devices).await? {
        control::Reply::Devices { devices } => {
            for d in devices {
                let synced = match d.last_synced_at {
                    Some(ms) => format!("last synced {}", ago(dn_store::now_ms() - ms)),
                    None if d.kind == "node" => "this Node".to_owned(),
                    None => "never synced".to_owned(),
                };
                println!("{}  {} ({}), {synced}", d.id, d.name, d.kind);
            }
            Ok(())
        }
        _ => Err("the Node answered something else".into()),
    }
}

/// "3 min ago", "2 h ago", "5 days ago".
#[cfg(unix)]
fn ago(ms: i64) -> String {
    let min = ms.max(0) / 60_000;
    match min {
        0 => "just now".into(),
        1..=59 => format!("{min} min ago"),
        60..=2879 => format!("{} h ago", min / 60),
        _ => format!("{} days ago", min / 1440),
    }
}

#[cfg(unix)]
async fn remove_command(data_dir: &Path, id: &str) -> Result<(), String> {
    let request = control::Request::RemoveDevice { id: id.to_owned() };
    match control::client_request(data_dir, &request).await? {
        control::Reply::Removed { name } => {
            eprintln!(
                "Removed {name}. It can't connect or sync again, and your other devices get new \
                 keys when they next sync. Its own copy of your data stays on it."
            );
            Ok(())
        }
        _ => Err("the Node answered something else".into()),
    }
}

#[cfg(not(unix))]
async fn devices_command(_data_dir: &Path) -> Result<(), String> {
    Err("dn node devices isn't available on Windows yet (#261)".into())
}

#[cfg(not(unix))]
async fn remove_command(_data_dir: &Path, _id: &str) -> Result<(), String> {
    Err("dn node remove-device isn't available on Windows yet (#261)".into())
}

#[cfg(unix)]
async fn delete_all_command(data_dir: &Path, confirm: Option<String>) -> Result<(), String> {
    delete::ensure_stopped(data_dir).await?;
    let plan = delete::plan(data_dir)?;
    eprintln!(
        "This deletes the Node {:?} and everything on it: its keys in {}, its database \
         (chats, memory, jobs) and its settings in {}.\n\
         {} paired device(s) keep their own copies but can't reach this Node again.\n\
         This can't be undone.",
        plan.name,
        plan.store,
        data_dir.display(),
        plan.devices
    );
    let typed = match confirm {
        Some(name) => name,
        None => {
            eprintln!("Type the Node's name to delete it: ");
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            line.trim().to_owned()
        }
    };
    if typed != plan.name {
        return Err("That isn't the Node's name. Nothing was deleted.".into());
    }
    let ended = delete::end_connect_sign_ins(data_dir, &|k| std::env::var_os(k)).await?;
    if ended > 0 {
        eprintln!("Ended {ended} Connect sign-in(s) at their services.");
    }
    let report = delete::delete_all(data_dir, &|k| std::env::var_os(k))?;
    eprintln!(
        "Deleted {} key(s) and {} file(s).",
        report.keys_deleted,
        report.files_deleted.len()
    );
    if report.folder_removed {
        eprintln!("Removed {}.", data_dir.display());
    } else if !report.left.is_empty() {
        eprintln!(
            "{} still holds files dn node didn't make, so it was kept: {}",
            data_dir.display(),
            report.left.join(", ")
        );
    }
    Ok(())
}

#[cfg(not(unix))]
async fn delete_all_command(_data_dir: &Path, _confirm: Option<String>) -> Result<(), String> {
    // Without a control channel (#261) there's no way to tell that the Node is stopped.
    Err("dn node delete-all isn't available on Windows yet (#261)".into())
}

#[cfg(unix)]
async fn pair_command(
    data_dir: &Path,
    address: Option<String>,
    relay: Option<String>,
) -> Result<(), String> {
    let config = NodeConfig::load(data_dir)?;
    let ask = |name: &str, kind: &str, numbers: &str| -> bool {
        eprintln!(
            "\n{name} ({kind}) wants to join.\nCheck numbers: {numbers}\n\
             Do they match the numbers on the device? Type yes to add it: "
        );
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("yes")
    };
    let show = |text: &str| eprintln!("{text}");
    let name = match relay {
        // Through a Relay the direct address is optional: a Node on a rented server has
        // no address that devices can reach.
        Some(relay) => control::client_pair_relay(data_dir, relay, address, ask, show).await?,
        None => {
            let address = dn_node::pair_address(&config, address)?;
            control::client_pair(data_dir, address, ask, show).await?
        }
    };
    eprintln!("Paired with {name}.");
    Ok(())
}

#[cfg(not(unix))]
async fn pair_command(
    _data_dir: &Path,
    _address: Option<String>,
    _relay: Option<String>,
) -> Result<(), String> {
    Err("dn node pair isn't available on Windows yet (#261)".into())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

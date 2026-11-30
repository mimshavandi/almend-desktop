//! What the library hands the launcher (`dn-sandbox-launch`): one JSON argument. The launcher
//! applies it to itself and then `exec`s the runtime, so the runtime starts already confined
//! and the app never needs code between `fork` and `exec` (no `unsafe`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The exit code the launcher uses when it refuses to start a run; its stderr then starts
/// with [`REFUSED_PREFIX`].
pub const REFUSED_EXIT: i32 = 125;
pub const REFUSED_PREFIX: &str = "dn-sandbox-launch: refused: ";
/// In a refusal when the system restricts user namespaces and the launcher isn't allowed
/// them (Ubuntu without the AppArmor profile, ADR-0021 Amendment B): the app shows the server
/// as needing the person's permission, not as failed.
pub const REFUSED_USERNS: &str = "user namespaces are restricted on this system";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchSpec {
    /// The runtime's executable (an absolute path).
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The whole environment of the runtime. **Never in the JSON argument**: it can hold a
    /// tool server's secrets, and any local user can read a process's arguments. The library
    /// sets it as the launcher's own environment instead, and the launcher passes that on.
    #[serde(skip)]
    pub env: Vec<(String, String)>,
    /// `RLIMIT_FSIZE`: no single file can grow past this.
    pub file_size_cap: u64,
    /// macOS: the Seatbelt profile `sandbox-exec` loads.
    pub profile: Option<PathBuf>,
    /// Linux: folders and files the run may read (no execute right).
    pub reads: Vec<PathBuf>,
    /// Linux: folders the run may write (and read).
    pub writes: Vec<PathBuf>,
    /// Linux: files the run may execute: the runtime and the dynamic loader.
    pub execs: Vec<PathBuf>,
    /// Linux: device files the run may read and write (`/dev/null`).
    pub devices: Vec<PathBuf>,
    /// Linux: a service's network (ADR-0021 Amendment A3). When set, the launcher gives the
    /// server its own user and network namespace with only a loopback, binds the proxy's
    /// listener inside it and hands that listener to the app; otherwise no network at all.
    #[serde(default)]
    pub net: Option<NetSpec>,
}

/// Where a service's network comes from on Linux.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetSpec {
    /// The port the listener is bound to inside the namespace, on `127.0.0.1`: the server's
    /// `HTTPS_PROXY`.
    pub port: u16,
    /// The app's Unix socket, in the service's private folder, that receives the listener.
    pub handoff: PathBuf,
}

//! Service runs (ADR-0021 Amendment A2, #515): a stdio MCP server in the sandbox, for as
//! long as it's connected. The same launcher and apply-then-verify step as a script run
//! (ADR-0021 §2), with these differences:
//! - it reads its package and its runtime, and writes only its own **state folder**, which
//!   persists between starts (token caches and the like);
//! - its only network is the app's egress proxy on loopback ([`crate::egress`]), when it has
//!   an allow-list; otherwise none;
//! - stdin and stdout are its channel to the app; the caller spawns the command with its own
//!   pipes.
//!
//! The sandbox profile is written to a fresh folder under the runs folder, never into the
//! state folder: the server can't change the sandbox it gets next time.

use crate::spec::LaunchSpec;
use crate::{Error, Runtime, Sandbox, io, make_private_dir_all};
use std::path::{Path, PathBuf};
use std::process::Command;

/// One stdio server to start in the sandbox.
#[derive(Clone, Debug)]
pub struct ServiceSpec {
    /// The server's id, for messages and logs.
    pub name: String,
    pub runtime: Runtime,
    /// The pinned package: readable, never writable.
    pub package_dir: PathBuf,
    /// Its own persistent folder (`<data>/mcp/<id>/`), created 0700 if missing: the only
    /// place it can write.
    pub state_dir: PathBuf,
    pub args: Vec<String>,
    /// Extra environment on top of the minimal one (the catalogue entry's; A5).
    pub env: Vec<(String, String)>,
    /// The egress proxy's loopback port, when the server has an allow-list.
    pub proxy_port: Option<u16>,
    /// `RLIMIT_FSIZE`: no single file can grow past this.
    pub file_size_cap: u64,
}

impl Sandbox {
    /// The command that starts `spec` in the sandbox: the launcher with the run's
    /// description. The caller sets stdin and stdout to pipes and spawns it. Refused
    /// ([`Error::Unavailable`]) where this OS can't give a service the network it asks for.
    pub fn service_command(&self, spec: &ServiceSpec) -> Result<Command, Error> {
        if spec.file_size_cap == 0 {
            return Err(Error::Limits("the file size cap must be above zero".into()));
        }
        unsupported(spec)?;
        make_private_dir_all(&spec.state_dir)
            .map_err(io(format!("the folder of tool server {}", spec.name)))?;
        let real =
            |p: &Path| std::fs::canonicalize(p).map_err(io(format!("{} isn't there", p.display())));
        let state = real(&spec.state_dir)?;
        let tmp = state.join("tmp");
        make_private_dir_all(&tmp).map_err(io("the server's temporary folder"))?;
        let program = real(&spec.runtime.program)?;
        let mut exes = vec![program.clone()];
        for e in &spec.runtime.executables {
            exes.push(real(e)?);
        }
        let mut reads = Vec::new();
        for d in &spec.runtime.read_dirs {
            reads.push(real(d)?);
        }
        reads.push(real(&spec.package_dir)?);
        let writes = vec![state.clone()];
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut env = vec![
            ("PATH".to_owned(), "/nonexistent".to_owned()),
            ("HOME".to_owned(), s(&state)),
            ("TMPDIR".to_owned(), s(&tmp)),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
        ];
        if let Some(port) = spec.proxy_port {
            let url = format!("http://127.0.0.1:{port}");
            for k in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
                env.push((k.to_owned(), url.clone()));
            }
        }
        env.extend(spec.env.iter().cloned());
        #[allow(unused_mut)]
        let mut launch = LaunchSpec {
            program,
            args: spec.args.clone(),
            cwd: state.clone(),
            env,
            file_size_cap: spec.file_size_cap,
            profile: None,
            reads: Vec::new(),
            writes: Vec::new(),
            execs: Vec::new(),
            devices: Vec::new(),
        };
        #[cfg(target_os = "macos")]
        {
            let dir = self.fresh_dir("svc")?;
            let profile = dir.join("profile.sb");
            std::fs::write(
                &profile,
                crate::macos::profile(&exes, &reads, &writes, spec.proxy_port),
            )
            .map_err(io("write the profile"))?;
            launch.profile = Some(profile);
        }
        #[cfg(target_os = "linux")]
        {
            let mut all = crate::linux::system_reads();
            all.extend(reads);
            exes.extend(crate::linux::loaders());
            launch.reads = all;
            launch.writes = writes;
            launch.execs = exes;
            launch.devices = crate::linux::devices();
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = (exes, reads, writes);
        let json = serde_json::to_string(&launch).map_err(|e| Error::Refused(e.to_string()))?;
        let mut cmd = Command::new(&self.launcher);
        // The environment, secrets included, is the launcher's own; only the description
        // without it goes in the argument, which any local user can read.
        cmd.arg(json)
            .env_clear()
            .envs(launch.env.iter().map(|(k, v)| (k, v)));
        Ok(cmd)
    }

    /// A new private folder `<runs>/<prefix>-<unique>/`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn fresh_dir(&self, prefix: &str) -> Result<PathBuf, Error> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = self.runs.join(format!(
            "{prefix}-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).map_err(io("the service's folder"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
                .map_err(io("the service's folder"))?;
        }
        Ok(dir)
    }
}

/// What this OS can't do for a service yet: network on Linux (the namespace with its
/// bridge comes next, A3), and anything on Windows (the LPAC relay spike, A-3).
fn unsupported(spec: &ServiceSpec) -> Result<(), Error> {
    if cfg!(target_os = "linux") && spec.proxy_port.is_some() {
        return Err(Error::Unavailable(
            "tool servers that need the network can't run sandboxed on Linux yet".into(),
        ));
    }
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Err(Error::Unavailable(
            "tool servers can't run sandboxed on this system yet".into(),
        ));
    }
    let _ = spec;
    Ok(())
}

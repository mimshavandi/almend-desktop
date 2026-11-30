//! Service runs (ADR-0021 Amendment A2, #515): a stdio MCP server in the sandbox, for as
//! long as it's connected. The same launcher and apply-then-verify step as a script run
//! (ADR-0021 §2), with these differences:
//! - it reads its package and its runtime, and writes only its own **state folder**, which
//!   persists between starts (token caches and the like);
//! - its only network is the app's egress proxy on loopback ([`crate::egress`]), when it has
//!   an allow-list; otherwise none. On Linux the server gets its own user and network
//!   namespace with only a loopback (Amendment A3): the launcher binds the proxy's port
//!   there and hands the listener to the app ([`NetHandoff`]), and the app's proxy accepts on
//!   it, with the same checks as every other connection;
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

/// What starts a service: the launcher's command and, on Linux for a server with a network,
/// the handoff that receives its listener.
pub struct ServiceCommand {
    /// The caller sets stdin and stdout to pipes and spawns it.
    pub command: Command,
    /// `Some` on Linux when the server has an allow-list. After spawning, the caller calls
    /// [`NetHandoff::receive`] with the child's pid and passes the listener to
    /// [`crate::egress::EgressProxy::attach`]. Without that the server has no network.
    pub handoff: Option<NetHandoff>,
}

impl Sandbox {
    /// The command that starts `spec` in the sandbox: the launcher with the run's
    /// description. Refused ([`Error::Unavailable`]) where this OS can't give a service the
    /// network it asks for.
    pub fn service_command(&self, spec: &ServiceSpec) -> Result<ServiceCommand, Error> {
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
        let program = crate::program_file(&spec.runtime.program, "The server's program")?;
        let mut exes = vec![program.clone()];
        for e in &spec.runtime.executables {
            exes.push(crate::program_file(e, "A program the server starts")?);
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
            net: None,
        };
        #[allow(unused_mut)]
        let mut handoff = None;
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
            if let Some(port) = spec.proxy_port {
                let h = NetHandoff::new(self.fresh_dir("svc")?, port)?;
                launch.net = Some(crate::spec::NetSpec {
                    port,
                    handoff: h.path(),
                });
                handoff = Some(h);
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = (exes, reads, writes);
        let json = serde_json::to_string(&launch).map_err(|e| Error::Refused(e.to_string()))?;
        let mut command = Command::new(&self.launcher);
        // The environment, secrets included, is the launcher's own; only the description
        // without it goes in the argument, which any local user can read.
        command
            .arg(json)
            .env_clear()
            .envs(launch.env.iter().map(|(k, v)| (k, v)));
        Ok(ServiceCommand { command, handoff })
    }

    /// A new private folder `<runs>/<prefix>-<unique>/`.
    #[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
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

/// What this OS can't do for a service yet: anything on Windows (the LPAC relay spike, A-3).
fn unsupported(spec: &ServiceSpec) -> Result<(), Error> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Err(Error::Unavailable(
            "tool servers can't run sandboxed on this system yet".into(),
        ));
    }
    let _ = spec;
    Ok(())
}

/// Receives the listener a server's launcher bound inside the server's network namespace
/// (Linux, Amendment A3). It's a Unix socket in the service's private folder (0700): only the
/// person's own processes can reach it, and the server can't (its seccomp filter denies
/// `AF_UNIX`, and Landlock doesn't let it see the folder). The folder is removed when this is
/// dropped.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct NetHandoff {
    dir: PathBuf,
    port: u16,
    #[cfg(target_os = "linux")]
    listener: std::os::unix::net::UnixListener,
}

impl Drop for NetHandoff {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(target_os = "linux")]
impl NetHandoff {
    fn new(dir: PathBuf, port: u16) -> Result<Self, Error> {
        let listener = std::os::unix::net::UnixListener::bind(dir.join("handoff.sock"))
            .map_err(io("the service's network handoff"))?;
        Ok(Self {
            dir,
            port,
            listener,
        })
    }

    fn path(&self) -> PathBuf {
        self.dir.join("handoff.sock")
    }

    /// Waits up to `timeout` for the launcher `pid` (the spawned child) to hand over the
    /// listener, and returns it only after checking:
    /// - the sender is that launcher, by its peer credentials (pid and uid);
    /// - it's in a network namespace other than the app's;
    /// - exactly one descriptor came, and it's a listening TCP socket bound to
    ///   `127.0.0.1:<port>`.
    ///
    /// Anything else is refused, and the server gets no network.
    pub fn receive(
        self,
        pid: u32,
        timeout: std::time::Duration,
    ) -> Result<std::net::TcpListener, Error> {
        use rustix::net::sockopt::{
            socket_acceptconn, socket_domain, socket_peercred, socket_type,
        };
        use rustix::net::{
            AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SocketType,
            getsockname, recvmsg,
        };
        use std::io::{ErrorKind, IoSliceMut};
        use std::mem::MaybeUninit;
        use std::net::{Ipv4Addr, SocketAddrV4};
        let refuse = |why: String| Error::Refused(format!("the server's network: {why}"));
        let deadline = std::time::Instant::now() + timeout;
        self.listener
            .set_nonblocking(true)
            .map_err(io("the service's network handoff"))?;
        let stream = loop {
            match self.listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return Err(refuse("the sandbox launcher didn't hand it over".into()));
                    }
                    // A launcher that refused has exited (a zombie until the caller waits):
                    // its reason is on its stderr, so stop waiting.
                    if exited(pid) {
                        return Err(refuse(
                            "the sandbox launcher stopped before handing it over".into(),
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(refuse(format!("accept: {e}"))),
            }
        };
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        stream
            .set_nonblocking(false)
            .and_then(|()| {
                stream.set_read_timeout(Some(left.max(std::time::Duration::from_millis(1))))
            })
            .map_err(io("the service's network handoff"))?;
        let cred =
            socket_peercred(&stream).map_err(|e| refuse(format!("peer credentials: {e}")))?;
        let peer = cred.pid.as_raw_nonzero().get();
        if u32::try_from(peer).ok() != Some(pid) {
            return Err(refuse(format!(
                "sent by process {peer}, not the launcher ({pid})"
            )));
        }
        if cred.uid != rustix::process::getuid() {
            return Err(refuse("sent by another user".into()));
        }
        let ns = |p: String| std::fs::read_link(&p).map_err(|e| refuse(format!("{p}: {e}")));
        if ns(format!("/proc/{pid}/ns/net"))? == ns("/proc/self/ns/net".into())? {
            return Err(refuse(
                "the launcher isn't in a network namespace of its own".into(),
            ));
        }
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
        let mut cmsg = RecvAncillaryBuffer::new(&mut space);
        let mut byte = [0u8; 1];
        recvmsg(
            &stream,
            &mut [IoSliceMut::new(&mut byte)],
            &mut cmsg,
            RecvFlags::CMSG_CLOEXEC,
        )
        .map_err(|e| refuse(format!("receive: {e}")))?;
        let mut fds = Vec::new();
        for m in cmsg.drain() {
            if let RecvAncillaryMessage::ScmRights(r) = m {
                fds.extend(r);
            }
        }
        let fd = match <[_; 1]>::try_from(fds) {
            Ok([fd]) => fd,
            Err(v) => return Err(refuse(format!("{} descriptors came, not one", v.len()))),
        };
        let is = |ok: bool, what: &str| if ok { Ok(()) } else { Err(refuse(what.into())) };
        let opt = |e| refuse(format!("checking the listener: {e}"));
        is(
            socket_domain(&fd).map_err(opt)? == AddressFamily::INET,
            "not an IPv4 socket",
        )?;
        is(
            socket_type(&fd).map_err(opt)? == SocketType::STREAM,
            "not a TCP socket",
        )?;
        is(socket_acceptconn(&fd).map_err(opt)?, "not listening")?;
        let bound = SocketAddrV4::try_from(getsockname(&fd).map_err(opt)?)
            .map_err(|_| refuse("not bound to an IPv4 address".into()))?;
        is(
            bound == SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port),
            &format!("bound to {bound}, not 127.0.0.1:{}", self.port),
        )?;
        Ok(std::net::TcpListener::from(fd))
    }
}

/// Whether process `pid` has exited: gone, or a zombie its parent hasn't waited for.
#[cfg(target_os = "linux")]
fn exited(pid: u32) -> bool {
    // The state is the field after the command name, which is in parentheses and may
    // contain spaces.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| {
        s.rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_none_or(|state| state == "Z" || state == "X")
    })
}

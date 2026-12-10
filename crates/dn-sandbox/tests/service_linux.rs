//! A service's network on Linux end to end (ADR-0021 Amendment A3, #515). A server in its
//! own user and network namespace reaches only the egress proxy, through the listener its
//! launcher handed to the app. It gets the allowed host, the proxy refuses the rest, and the
//! server can make no namespace, no Unix or netlink socket and no direct connection, and
//! holds no socket it didn't open.
//!
//! Where the system restricts user namespaces (Ubuntu 23.10 and later) and the launcher
//! isn't covered by its AppArmor profile, the run must be **refused with the reason**
//! instead; that's what's checked there. `DN_SANDBOX_LAUNCHER` points the test at a launcher
//! installed as `/usr/bin/dn-sandbox-launch` under the profile.
#![cfg(target_os = "linux")]

use dn_sandbox::egress::{AllowList, EgressProxy, Resolver};
use dn_sandbox::{Runtime, Sandbox, ServiceSpec};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

const LAUNCHER: &str = env!("CARGO_BIN_EXE_dn-sandbox-launch");
const PROBE: &str = env!("CARGO_BIN_EXE_dn-sandbox-probe");

fn launcher() -> PathBuf {
    std::env::var_os("DN_SANDBOX_LAUNCHER").map_or_else(|| PathBuf::from(LAUNCHER), PathBuf::from)
}

/// Whether this system lets the launcher make a user namespace with rights inside it.
/// `DN_SANDBOX_REQUIRE_NETWORK=1` (the release check, docs/releasing.md) makes the full
/// network path required: the test then fails instead of checking the refusal.
fn namespaces_allowed(launcher: &std::path::Path) -> bool {
    let restricted =
        std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
            .is_ok_and(|v| v.trim() == "1");
    let allowed = !restricted || launcher == std::path::Path::new("/usr/bin/dn-sandbox-launch");
    assert!(
        allowed || std::env::var_os("DN_SANDBOX_REQUIRE_NETWORK").is_none(),
        "DN_SANDBOX_REQUIRE_NETWORK is set, but user namespaces are restricted here and the \
         launcher isn't /usr/bin/dn-sandbox-launch under its AppArmor profile"
    );
    allowed
}

/// An echo server on the host's loopback: the "allowed host" the proxy connects to.
fn echo() -> SocketAddr {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut b = [0u8; 1024];
                while let Ok(n) = c.read(&mut b) {
                    if n == 0 || c.write_all(&b[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

struct World {
    base: PathBuf,
    sandbox: Sandbox,
}

impl World {
    fn new(name: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("dn-sandbox-net-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("pkg")).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        let sandbox = Sandbox::new(launcher(), &base.join("data")).unwrap();
        Self { base, sandbox }
    }

    fn spec(&self, args: Vec<String>, proxy_port: u16) -> ServiceSpec {
        ServiceSpec {
            name: "net-probe".into(),
            runtime: Runtime {
                program: PathBuf::from(PROBE),
                executables: vec![],
                read_dirs: vec![],
            },
            package_dir: self.base.join("pkg"),
            state_dir: self.base.join("state"),
            args,
            env: vec![],
            proxy_port: Some(proxy_port),
            file_size_cap: 1 << 20,
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// The probe's JSON lines, by probe name: (ok, detail, kind).
fn lines(out: &str) -> std::collections::HashMap<String, (bool, String, String)> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|v| {
            (
                v["probe"].as_str().unwrap_or_default().to_owned(),
                (
                    v["ok"].as_bool().unwrap_or(false),
                    v["detail"].as_str().unwrap_or_default().to_owned(),
                    v["kind"].as_str().unwrap_or_default().to_owned(),
                ),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_reaches_only_the_proxy_from_its_own_namespace() {
    let w = World::new("probes");
    let target = echo();
    // Allowed by name; the test's resolver sends both names to loopback, and its address
    // policy lets loopback through, so only the allow-list decides.
    let allowed = format!("allowed.test:{}", target.port());
    let refused = format!("refused.test:{}", target.port());
    let resolve: Resolver = Arc::new(move |_host: String, port: u16| {
        Box::pin(async move { Ok(vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]) })
    });
    let proxy = EgressProxy::start_with(
        AllowList::parse(std::slice::from_ref(&allowed)).unwrap(),
        resolve,
        |_| true,
    )
    .await
    .unwrap();
    // A reachable Unix socket: the probe's connect must fail on seccomp, not on the path.
    let unix = w.base.join("reachable.sock");
    let _unix = std::os::unix::net::UnixListener::bind(&unix).unwrap();
    let port = 47_311;
    let args = vec![
        "service".into(),
        port.to_string(),
        allowed.clone(),
        refused.clone(),
        unix.to_string_lossy().into_owned(),
    ];
    let launcher = launcher();
    let sc = w.sandbox.service_command(&w.spec(args, port)).unwrap();
    let handoff = sc
        .handoff
        .expect("a server with an allow-list gets a handoff on Linux");
    let mut cmd = sc.command;
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let received =
        tokio::task::spawn_blocking(move || handoff.receive(pid, Duration::from_secs(10)))
            .await
            .unwrap();
    if !namespaces_allowed(&launcher) {
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            received.is_err(),
            "no listener can come without a namespace"
        );
        assert_eq!(
            out.status.code(),
            Some(dn_sandbox::spec::REFUSED_EXIT),
            "{err}"
        );
        assert!(
            err.contains("needs your permission first"),
            "the refusal says why: {err}"
        );
        eprintln!(
            "user namespaces are restricted here: checked that the run is refused, with the reason"
        );
        return;
    }
    proxy.attach(received.unwrap()).unwrap();
    let out = tokio::task::spawn_blocking(move || child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    let p = lines(&stdout);
    let get = |k: &str| {
        p.get(k)
            .cloned()
            .unwrap_or_else(|| panic!("no probe {k:?}:\n{stdout}"))
    };
    // Through the proxy: the allowed host is tunnelled, the other refused and logged.
    assert!(get("proxy: allowed host").1.contains(" 200"), "{stdout}");
    assert!(get("proxy: refused host").1.contains(" 403"), "{stdout}");
    let log = proxy.refusals();
    assert!(log.iter().any(|r| r.target == refused), "{log:?}");
    // What the server must not do.
    for k in [
        "net: a public address directly",
        "net: UDP out",
        "ns: a user namespace",
        "ns: setns",
        "process: a child",
        "socket: raw IPv4",
        "socket: vsock",
        "socket: the app's handoff",
        "socket: netlink",
        "fd: sockets it didn't open",
    ] {
        let (ok, detail, _) = get(k);
        assert!(!ok, "{k} must fail: {detail}\n{stdout}");
    }
    // Denied by seccomp (EPERM), not merely failing: these sockets can't even be made.
    for k in [
        "ns: a user namespace",
        "ns: setns",
        "process: a child",
        "socket: raw IPv4",
        "socket: vsock",
        "socket: the app's handoff",
        "socket: netlink",
    ] {
        assert_eq!(get(k).2, "PermissionDenied", "{k}: {stdout}");
    }
    // No route out of the namespace at all, not just a refused connection.
    let direct = get("net: a public address directly").1;
    assert!(direct.contains("unreachable"), "{direct}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handoff_from_another_process_is_refused() {
    let w = World::new("wrong-pid");
    let launcher = launcher();
    if !namespaces_allowed(&launcher) {
        eprintln!("user namespaces are restricted here; the refusal is checked by the other test");
        return;
    }
    let sc = w
        .sandbox
        .service_command(&w.spec(vec!["noop".into()], 47_312))
        .unwrap();
    let handoff = sc.handoff.unwrap();
    let mut cmd = sc.command;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    // Waiting for a different pid: the launcher's handoff must not be taken.
    let wrong = child.id() + 1;
    let r = tokio::task::spawn_blocking(move || handoff.receive(wrong, Duration::from_secs(10)))
        .await
        .unwrap();
    let _ = child.wait();
    let e = r
        .expect_err("a listener from another process is refused")
        .to_string();
    assert!(e.contains("not the launcher"), "{e}");
}

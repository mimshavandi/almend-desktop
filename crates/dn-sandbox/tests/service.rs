//! Service runs end to end on macOS (ADR-0021 Amendment A2, #515): a long-lived server in
//! the real sandbox talks over stdin and stdout, writes only its state folder, reads none of
//! the person's files, and reaches only the egress proxy's port.
#![cfg(target_os = "macos")]

use dn_sandbox::{Runtime, Sandbox, ServiceSpec};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Stdio;

const LAUNCHER: &str = env!("CARGO_BIN_EXE_dn-sandbox-launch");

struct World {
    base: PathBuf,
    sandbox: Sandbox,
}

impl World {
    fn new(name: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("dn-sandbox-svc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("home")).unwrap();
        std::fs::create_dir_all(base.join("pkg")).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        std::fs::write(base.join("home/secret.txt"), "id_rsa\n").unwrap();
        std::fs::write(base.join("pkg/server.txt"), "package\n").unwrap();
        let sandbox = Sandbox::new(PathBuf::from(LAUNCHER), &base.join("data")).unwrap();
        Self { base, sandbox }
    }

    fn spec(&self, program: &str, args: &[&str], proxy_port: Option<u16>) -> ServiceSpec {
        ServiceSpec {
            name: "test".into(),
            runtime: Runtime {
                program: PathBuf::from(program),
                executables: vec![],
                read_dirs: vec![],
            },
            package_dir: self.base.join("pkg"),
            state_dir: self.base.join("data/mcp/test"),
            args: args.iter().map(|s| s.to_string()).collect(),
            env: vec![],
            proxy_port,
            file_size_cap: 1 << 20,
        }
    }

    fn status(&self, spec: &ServiceSpec) -> i32 {
        self.sandbox
            .service_command(spec)
            .unwrap()
            .command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .code()
            .unwrap_or(-1)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_service_talks_over_stdio_and_writes_only_its_state_folder() {
    let w = World::new("stdio");
    let secret = w.base.join("home/secret.txt");
    let pkg = w.base.join("pkg/server.txt");
    // Shell built-ins only: the profile denies starting other programs' processes.
    let script = format!(
        "read line; echo \"got $line\"; \
         echo kept > \"$HOME/cache.txt\" && echo state-ok; \
         if {{ echo x > \"{home}/stolen.txt\"; }} 2>/dev/null; then echo home-WRITTEN; fi; \
         if {{ read s < \"{secret}\"; }} 2>/dev/null; then echo secret-READ; fi; \
         if {{ read p < \"{pkg}\"; }} 2>/dev/null; then echo package-ok; fi; \
         echo done",
        home = w.base.join("home").display(),
        secret = secret.display(),
        pkg = pkg.display(),
    );
    let mut spec = w.spec("/bin/sh", &["-c", &script], None);
    // macOS's /bin/sh re-execs bash.
    spec.runtime.executables = vec![PathBuf::from("/bin/bash")];
    let mut child = w
        .sandbox
        .service_command(&spec)
        .unwrap()
        .command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let lines: Vec<String> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(Result::unwrap)
        .collect();
    let mut err = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err).unwrap();
    child.wait().unwrap();
    assert_eq!(
        lines,
        ["got hello", "state-ok", "package-ok", "done"],
        "{lines:?} {err}"
    );
    assert_eq!(
        std::fs::read_to_string(w.base.join("data/mcp/test/cache.txt")).unwrap(),
        "kept\n"
    );
    assert!(!w.base.join("home/stolen.txt").exists());
    // The profile isn't in the state folder, so the server can't change its next sandbox.
    let state: Vec<_> = std::fs::read_dir(w.base.join("data/mcp/test"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!state.iter().any(|n| n.ends_with(".sb")), "{state:?}");
}

/// A secret in a server's environment reaches the server, and never the launcher's
/// arguments, which any local user can read.
#[test]
fn secrets_reach_the_server_through_its_environment_never_the_arguments() {
    let w = World::new("env");
    let mut spec = w.spec("/bin/sh", &["-c", "echo \"token=$API_TOKEN\""], None);
    spec.runtime.executables = vec![PathBuf::from("/bin/bash")];
    spec.env = vec![("API_TOKEN".into(), "s3cr3t-value".into())];
    let cmd = w.sandbox.service_command(&spec).unwrap().command;
    let argv: Vec<String> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(argv.iter().all(|a| !a.contains("s3cr3t-value")), "{argv:?}");
    let out = w
        .sandbox
        .service_command(&spec)
        .unwrap()
        .command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "token=s3cr3t-value"
    );
}

#[test]
fn a_service_reaches_only_the_proxy_port() {
    let w = World::new("net");
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let (pp, op) = (
        proxy.local_addr().unwrap().port().to_string(),
        other.local_addr().unwrap().port().to_string(),
    );
    let port = proxy.local_addr().unwrap().port();
    let nc = |host: &str, p: &str, proxy_port| {
        w.status(&w.spec("/usr/bin/nc", &["-z", "-w", "2", host, p], proxy_port))
    };
    assert_eq!(
        nc("127.0.0.1", &pp, Some(port)),
        0,
        "the proxy is reachable"
    );
    assert_ne!(
        nc("127.0.0.1", &op, Some(port)),
        0,
        "another loopback port isn't"
    );
    assert_ne!(nc("1.1.1.1", "443", Some(port)), 0, "the internet isn't");
    assert_ne!(
        nc("127.0.0.1", &pp, None),
        0,
        "without a proxy, no network at all"
    );
}

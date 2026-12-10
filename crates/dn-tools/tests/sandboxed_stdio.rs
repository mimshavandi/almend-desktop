//! Stdio servers in the OS sandbox (ADR-0021 Amendment A, #515): a stored config without
//! the choice keeps running as before; a sandboxed one starts through the launcher with its
//! own egress proxy, which lives and restarts with the connection.

mod common;

use common::fixture_server_path;
use dn_tools::{
    McpClient, McpServerConfig, McpTransport, MemorySecretStore, SandboxSettings, StdioSandbox,
};
use std::sync::Arc;

#[test]
fn a_config_without_the_choice_reads_as_missing() {
    let old = r#"{"id":"fs","transport":{"type":"stdio","command":"npx","args":["-y","pkg"]}}"#;
    let cfg: McpServerConfig = serde_json::from_str(old).unwrap();
    let McpTransport::Stdio { sandbox, .. } = &cfg.transport else {
        panic!("stdio")
    };
    assert_eq!(*sandbox, StdioSandbox::Missing);
    cfg.validate().unwrap();
    // The choice round-trips, so a stored "run without sandbox" or settings stay as chosen.
    for choice in [
        StdioSandbox::Unsandboxed,
        StdioSandbox::Sandboxed(SandboxSettings {
            allow: vec!["api.example.com:443".into()],
            ..Default::default()
        }),
    ] {
        let mut c = McpServerConfig::stdio("fs", "/usr/local/bin/server", vec![]);
        if let McpTransport::Stdio { sandbox, .. } = &mut c.transport {
            *sandbox = choice.clone();
        }
        let back: McpServerConfig =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}

fn sandboxed(command: &str, allow: &[&str]) -> McpServerConfig {
    let mut c = McpServerConfig::stdio("fixture", command, vec![]);
    if let McpTransport::Stdio { sandbox, .. } = &mut c.transport {
        *sandbox = StdioSandbox::Sandboxed(SandboxSettings {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        });
    }
    c
}

/// A full path on this OS: `/usr/bin/server` has no drive, so on Windows it isn't one.
const FULL: &str = if cfg!(windows) {
    r"C:\Program Files\server\server.exe"
} else {
    "/usr/bin/server"
};

#[test]
fn a_sandboxed_config_needs_a_full_path_and_a_valid_allow_list() {
    let e = sandboxed("npx", &[]).validate().unwrap_err();
    assert!(e.to_string().contains("full path"), "{e}");
    let e = sandboxed(FULL, &["1.2.3.4:443"]).validate().unwrap_err();
    assert!(e.to_string().contains("allowed hosts"), "{e}");
    sandboxed(FULL, &["api.example.com:443"])
        .validate()
        .unwrap();
    // A drive-less path is still not a full path on Windows.
    if cfg!(windows) {
        let e = sandboxed("/usr/bin/server", &[]).validate().unwrap_err();
        assert!(e.to_string().contains("full path"), "{e}");
    }
}

/// No fallback: without a choice the server doesn't start, and says so in a typed error.
#[tokio::test]
async fn a_server_without_a_choice_doesnt_start() {
    let c = McpClient::new(
        McpServerConfig::stdio("fixture", fixture_server_path().to_string_lossy(), vec![]),
        Arc::new(MemorySecretStore::new()),
    )
    .unwrap();
    let e = c.connect().await.unwrap_err();
    assert_eq!(e.kind, dn_tools::error::ToolErrorKind::NeedsSandboxChoice);
    assert!(
        e.to_string()
            .contains("Choose whether fixture runs in the sandbox"),
        "{e}"
    );
}

#[tokio::test]
async fn without_a_sandbox_in_the_app_a_sandboxed_server_doesnt_start() {
    let c = McpClient::new(
        sandboxed(&fixture_server_path().to_string_lossy(), &[]),
        Arc::new(MemorySecretStore::new()),
    )
    .unwrap();
    let e = c.connect().await.unwrap_err();
    assert!(e.to_string().contains("sandbox"), "{e}");
}

/// End to end in the real sandbox, on macOS and Linux (a server with allowed hosts gets its
/// own network namespace there, ADR-0021 Amendment A3).
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod real_sandbox {
    use super::*;
    use std::path::PathBuf;

    /// Linux on an Ubuntu that restricts user namespaces, with the test's launcher not under
    /// the AppArmor profile: a server with a network can't be sandboxed there, and must say so.
    /// `DN_SANDBOX_REQUIRE_NETWORK=1` (the release check, docs/releasing.md) makes the full
    /// network path required: the test then fails instead of checking the refusal.
    fn namespaces_restricted() -> bool {
        let restricted = cfg!(target_os = "linux")
            && std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
                .is_ok_and(|v| v.trim() == "1");
        assert!(
            !restricted || std::env::var_os("DN_SANDBOX_REQUIRE_NETWORK").is_none(),
            "DN_SANDBOX_REQUIRE_NETWORK is set, but user namespaces are restricted here"
        );
        restricted
    }

    /// dn-sandbox's launcher, built with the workspace (`cargo test --workspace`).
    fn launcher() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        exe.ancestors()
            .map(|d| d.join("dn-sandbox-launch"))
            .find(|p| p.is_file())
            .expect("dn-sandbox-launch next to the test binaries; run `cargo test --workspace`")
    }

    fn client(allow: &[&str]) -> (McpClient, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "dn-tools-sbx-{}-{}",
            std::process::id(),
            allow.len()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        let sandbox = Arc::new(dn_sandbox::Sandbox::new(launcher(), &base.join("data")).unwrap());
        let fixture = std::fs::canonicalize(fixture_server_path()).unwrap();
        let c = McpClient::new(
            sandboxed(&fixture.to_string_lossy(), allow),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap()
        .with_sandbox(sandbox, base.join("data/mcp"));
        (c, base)
    }

    #[tokio::test]
    async fn a_sandboxed_server_answers_over_stdio() {
        let (c, base) = client(&[]);
        c.connect().await.unwrap();
        let tools = c.list_tools().await.unwrap();
        assert!(tools.iter().any(|t| t.name == "echo"), "{tools:?}");
        assert!(
            c.egress_proxy().await.is_none(),
            "no allowed hosts, no proxy"
        );
        assert!(base.join("data/mcp/fixture").is_dir(), "its state folder");
        c.shutdown().await;
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn its_proxy_lives_and_restarts_with_the_connection() {
        let (c, base) = client(&["api.example.com:443"]);
        if namespaces_restricted() {
            let e = c
                .connect()
                .await
                .expect_err("no network namespace, no start");
            assert!(e.to_string().contains("needs your permission first"), "{e}");
            assert_eq!(
                e.kind,
                dn_tools::error::ToolErrorKind::NeedsSandboxPermission,
                "{e}"
            );
            assert_eq!(
                c.status(),
                dn_tools::ConnectionStatus::NeedsSandboxPermission
            );
            let _ = std::fs::remove_dir_all(base);
            return;
        }
        c.connect().await.unwrap();
        let (first, _) = c.egress_proxy().await.expect("a proxy while connected");
        assert!(tokio::net::TcpStream::connect(first).await.is_ok());
        // A restart starts a new proxy before the server, with the same allow-list.
        c.restart().await.unwrap();
        let (second, refused) = c.egress_proxy().await.expect("a proxy after the restart");
        assert_eq!(refused, 0);
        assert!(tokio::net::TcpStream::connect(second).await.is_ok());
        c.shutdown().await;
        assert!(c.egress_proxy().await.is_none());
        // Once the connection is gone, so is its proxy.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            tokio::net::TcpStream::connect(second).await.is_err(),
            "the proxy closed"
        );
        let _ = std::fs::remove_dir_all(base);
    }
}

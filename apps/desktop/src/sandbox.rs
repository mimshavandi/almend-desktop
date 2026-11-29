//! The sandbox for local tool servers (ADR-0021 Amendment A, #515): finds the launcher that
//! ships with the app and checks this computer can sandbox.
//!
//! The launcher (`dn-sandbox-launch`) sits next to the app's own executable (macOS
//! `Contents/MacOS`, `/usr/bin` for the .deb and .rpm, `usr/bin` in the AppImage). A
//! development build finds the one `cargo build -p dn-sandbox` puts in the same `target`
//! folder.
//!
//! There is no unsandboxed fallback. Where the sandbox can't be set up, [`Setup::problem`]
//! says why in words for the person, and a sandboxed server's row shows it. A server the
//! person chose to run without the sandbox doesn't need it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The launcher's file name on this OS.
pub const LAUNCHER: &str = if cfg!(windows) {
    "dn-sandbox-launch.exe"
} else {
    "dn-sandbox-launch"
};

/// Where each sandboxed server keeps its own folder (`<data folder>/mcp/<id>/`).
pub const STATE_DIR: &str = "mcp";

/// The sandbox on this computer, or why there isn't one.
pub struct Setup {
    /// Set when the sandbox can be used.
    pub sandbox: Option<Arc<dn_sandbox::Sandbox>>,
    /// Why not, in words for the person. Always set when `sandbox` is `None`.
    pub problem: Option<String>,
    /// The folder the servers' own folders live under.
    pub state_root: Option<PathBuf>,
}

impl Setup {
    fn unavailable(problem: impl Into<String>) -> Self {
        Self {
            sandbox: None,
            problem: Some(problem.into()),
            state_root: None,
        }
    }
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("available", &self.sandbox.is_some())
            .field("problem", &self.problem)
            .finish()
    }
}

/// The launcher next to this program's executable.
pub fn launcher_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(LAUNCHER)))
}

/// Checks the sandbox with the launcher at `launcher`, keeping its files under `data_dir`.
pub fn open(launcher: Option<&Path>, data_dir: Option<&Path>) -> Setup {
    if cfg!(windows) {
        return Setup::unavailable("The sandbox isn't available on Windows yet.");
    }
    let Some(data_dir) = data_dir else {
        return Setup::unavailable("There is no data folder to keep the sandbox's files in.");
    };
    let Some(launcher) = launcher.filter(|l| l.is_file()) else {
        return Setup::unavailable(
            "The sandbox helper (dn-sandbox-launch) isn't installed with this copy of Almend.",
        );
    };
    match dn_sandbox::Sandbox::new(launcher.to_path_buf(), data_dir) {
        Ok(sb) => Setup {
            sandbox: Some(Arc::new(sb)),
            problem: None,
            state_root: Some(data_dir.join(STATE_DIR)),
        },
        Err(e) => Setup::unavailable(reason(&e)),
    }
}

/// What to tell the person when the sandbox can't be set up. `Unavailable` carries wording
/// for the person already (the kernel is too old, this macOS has no `sandbox-exec`...).
fn reason(e: &dn_sandbox::Error) -> String {
    let text = e.to_string();
    let text = text.trim().trim_end_matches('.');
    if text.is_empty() {
        "The sandbox couldn't be set up on this computer.".to_owned()
    } else {
        format!("The sandbox isn't available: {text}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_launcher_says_so() {
        let dir = std::env::temp_dir();
        let s = open(Some(&dir.join("no-such-launcher")), Some(&dir));
        assert!(s.sandbox.is_none());
        if !cfg!(windows) {
            assert!(
                s.problem
                    .as_deref()
                    .is_some_and(|p| p.contains("dn-sandbox-launch")),
                "{s:?}"
            );
        }
    }

    #[test]
    fn no_launcher_path_and_no_data_folder_are_each_a_clear_problem() {
        let dir = std::env::temp_dir();
        assert!(open(None, Some(&dir)).problem.is_some());
        assert!(open(Some(&dir), None).problem.is_some());
    }

    #[test]
    fn the_reason_is_a_sentence_for_the_person() {
        let e = dn_sandbox::Error::Unavailable("this macOS has no sandbox-exec.".into());
        assert_eq!(
            reason(&e),
            "The sandbox isn't available: this macOS has no sandbox-exec."
        );
        let empty = dn_sandbox::Error::Unavailable(String::new());
        assert_eq!(
            reason(&empty),
            "The sandbox couldn't be set up on this computer."
        );
    }
}

//! The person's permission for the sandbox to give tool servers their own network, on an
//! Ubuntu that restricts user namespaces (ADR-0021 Amendment B, Option 1 with consent; the
//! Design System's SandboxPermission).
//!
//! The `.deb` ships the launcher's AppArmor profile inactive, under `/usr/share`, with two
//! root helpers and their polkit actions (`packaging/linux`). Nothing here runs as root: the
//! app asks `pkexec` to run one fixed helper, with no arguments, and the system asks for the
//! password. The helpers' exit codes become the dialog's causes.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// Where the pieces are on a system with Almend's `.deb`.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Ubuntu's switch: `1` when unprivileged user namespaces are restricted.
    pub restriction: PathBuf,
    pub pkexec: PathBuf,
    pub allow_helper: PathBuf,
    pub remove_helper: PathBuf,
    /// The profile the package shipped, inactive.
    pub shipped: PathBuf,
    /// The profile once the person agreed.
    pub installed: PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            restriction: "/proc/sys/kernel/apparmor_restrict_unprivileged_userns".into(),
            pkexec: "/usr/bin/pkexec".into(),
            allow_helper: "/usr/libexec/almend/almend-sandbox-allow".into(),
            remove_helper: "/usr/libexec/almend/almend-sandbox-remove".into(),
            shipped: "/usr/share/almend/apparmor/usr.bin.dn-sandbox-launch".into(),
            installed: "/etc/apparmor.d/usr.bin.dn-sandbox-launch".into(),
        }
    }
}

/// The rule's state, as Settings › Tools › Sandbox on this computer shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SandboxPermission {
    /// Not Linux, or this Linux doesn't restrict user namespaces: the row isn't shown.
    NotNeeded,
    /// Restricted, but this install has no helpers (an AppImage or tarball).
    NoPackage,
    NotAllowed,
    /// Allowed since this time (milliseconds since 1970).
    Allowed {
        since_ms: i64,
    },
    /// The agreed rule differs from the one this version ships: off until the person
    /// reviews it (a wider rule is never refreshed quietly).
    NeedsReview,
}

/// What the person sees when allowing or removing didn't work. Each maps to one line of the
/// dialog's "Couldn't add the rule" message, or to "Nothing was changed."
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    NoPassword,
    NoPackage,
    TooOld,
    NotRunning,
    DidntLoad,
    /// Remove: the file is gone, but AppArmor still has the rule loaded.
    StillLoaded,
    Other(String),
}

impl Failure {
    pub fn message(&self) -> String {
        match self {
            Self::Cancelled => "Nothing was changed.".into(),
            Self::NoPassword => "Couldn't add the rule: your system has no way to ask for your \
                 password here. Nothing was changed."
                .into(),
            Self::NoPackage => "Couldn't add the rule: the helper isn't installed (reinstall \
                 Almend's .deb). Nothing was changed."
                .into(),
            Self::TooOld => "Couldn't add the rule: this system's AppArmor is too old for it. \
                 Nothing was changed."
                .into(),
            Self::NotRunning => "Couldn't add the rule: AppArmor isn't running on this \
                 system. Nothing was changed."
                .into(),
            Self::DidntLoad => {
                "Couldn't add the rule: AppArmor didn't load it. Nothing was changed.".into()
            }
            Self::StillLoaded => "Couldn't fully remove the rule: AppArmor still has it loaded. \
                 Restart your computer to finish removing it."
                .into(),
            Self::Other(why) => format!("Couldn't change the rule: {why}. Nothing was changed."),
        }
    }

    /// From `pkexec`'s exit code: the helper's own codes, or pkexec's 126 (the person
    /// dismissed the prompt) and 127 (not authorised, or no agent to ask). `removing`: the
    /// remove helper's 13 means the rule is still loaded; the allow helper's, that it didn't
    /// load.
    fn from_exit(code: Option<i32>, removing: bool) -> Self {
        match code {
            Some(10) => Self::NoPackage,
            Some(11) => Self::TooOld,
            Some(12) => Self::NotRunning,
            Some(13) if removing => Self::StillLoaded,
            Some(13) => Self::DidntLoad,
            Some(126) => Self::Cancelled,
            Some(127) => Self::NoPassword,
            Some(c) => Self::Other(format!("the helper exited with {c}")),
            None => Self::Other("the helper was stopped".into()),
        }
    }
}

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

/// The rule's state on this computer.
pub fn status(paths: &Paths) -> SandboxPermission {
    let restricted = std::fs::read_to_string(&paths.restriction).is_ok_and(|v| v.trim() == "1");
    if !cfg!(target_os = "linux") || !restricted {
        return SandboxPermission::NotNeeded;
    }
    if !is_file(&paths.allow_helper) || !is_file(&paths.remove_helper) || !is_file(&paths.shipped) {
        return SandboxPermission::NoPackage;
    }
    let Ok(installed) = std::fs::read(&paths.installed) else {
        return SandboxPermission::NotAllowed;
    };
    if std::fs::read(&paths.shipped).ok().as_deref() != Some(installed.as_slice()) {
        return SandboxPermission::NeedsReview;
    }
    let since_ms = std::fs::metadata(&paths.installed)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    SandboxPermission::Allowed { since_ms }
}

/// Set by [`cancel`] while a helper waits for the password: the waiting `pkexec` is stopped.
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// One helper at a time: a second Allow or Remove while one waits is refused.
static RUNNING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Stops a helper that's waiting for the password (the dialog's Not now while waiting). The
/// person may signal it: `pkexec` keeps their real user id until the helper starts, and once
/// it has, the signal is refused and the helper finishes.
pub fn cancel() {
    CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Runs one helper through `pkexec`. Blocks while the system asks for the password.
fn run_helper(paths: &Paths, helper: &Path) -> Result<(), Failure> {
    let removing = helper == paths.remove_helper;
    use std::io::Read;
    if !is_file(&paths.pkexec) {
        return Err(Failure::NoPassword);
    }
    if !is_file(helper) {
        return Err(Failure::NoPackage);
    }
    let Ok(_one) = RUNNING.try_lock() else {
        return Err(Failure::Other(
            "another change is waiting for your password".into(),
        ));
    };
    CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut child = std::process::Command::new(&paths.pkexec)
        .arg(helper)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Failure::Other(format!("couldn't start pkexec ({e})")))?;
    let mut stopped = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(Failure::Other(format!("couldn't wait for pkexec ({e})"))),
        }
        // Not now: stop pkexec while it waits for the password. Once the helper runs as
        // root the signal is refused, and then the helper's own result decides.
        if CANCEL.swap(false, std::sync::atomic::Ordering::SeqCst) && child.kill().is_ok() {
            stopped = true;
            match child.wait() {
                Ok(status) => break status,
                Err(e) => return Err(Failure::Other(format!("couldn't wait for pkexec ({e})"))),
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    // Stopped by Not now (no exit code: it ended on the signal) before anything ran.
    if stopped && status.code().is_none() {
        return Err(Failure::Cancelled);
    }
    let mut stderr = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut stderr);
    }
    let failure = Failure::from_exit(status.code(), removing);
    tracing::warn!(
        "sandbox permission helper {} failed: {failure:?}; stderr: {}",
        helper.display(),
        stderr.chars().take(400).collect::<String>()
    );
    Err(failure)
}

/// Adds the rule: the allow helper, then the new state.
pub fn allow(paths: &Paths) -> Result<SandboxPermission, Failure> {
    run_helper(paths, &paths.allow_helper)?;
    Ok(status(paths))
}

/// Removes the rule: the remove helper, then the new state.
pub fn remove(paths: &Paths) -> Result<SandboxPermission, Failure> {
    run_helper(paths, &paths.remove_helper)?;
    Ok(status(paths))
}

pub mod commands {
    use super::{Failure, Paths, SandboxPermission};
    use crate::commands::AppStateRef;
    use crate::error::IpcError;
    use std::sync::Arc;

    type IpcResult<T> = Result<T, IpcError>;

    fn ipc(f: Failure) -> IpcError {
        let code = if f == Failure::Cancelled {
            "sandbox_permission_cancelled"
        } else {
            "sandbox_permission_failed"
        };
        IpcError::new(code, f.message())
    }

    async fn blocking<T: Send + 'static>(
        f: impl FnOnce() -> Result<T, Failure> + Send + 'static,
    ) -> IpcResult<T> {
        tauri::async_runtime::spawn_blocking(f)
            .await
            .map_err(|e| IpcError::new("sandbox_permission_failed", e.to_string()))?
            .map_err(ipc)
    }

    /// Restarts every sandboxed local server with allowed hosts, so a change to the rule
    /// takes effect: after Allow the one that asked starts; after Remove running ones stop
    /// and say they need the permission.
    async fn restart_networked(state: &AppStateRef<'_>) {
        let st = Arc::clone(state.inner());
        let Some(exec) = st.executor.clone() else {
            return;
        };
        let Ok(settings) = st.settings() else {
            return;
        };
        for cfg in settings.mcp_servers {
            let networked = matches!(
                &cfg.transport,
                dn_tools::McpTransport::Stdio {
                    sandbox: dn_tools::StdioSandbox::Sandboxed(s),
                    ..
                } if !s.allow.is_empty()
            );
            if networked {
                let epoch = st.mcp_epoch_now();
                st.connect_mcp_server(&exec, cfg, epoch).await;
            }
        }
    }

    /// Settings › Tools › Sandbox on this computer: the rule's state.
    #[tauri::command]
    pub async fn sandbox_permission_status() -> IpcResult<SandboxPermission> {
        blocking(|| Ok(super::status(&Paths::default()))).await
    }

    /// The dialog's Allow: the system asks for the password, then the rule is added.
    #[tauri::command]
    pub async fn sandbox_permission_allow(state: AppStateRef<'_>) -> IpcResult<SandboxPermission> {
        let s = blocking(|| super::allow(&Paths::default())).await?;
        restart_networked(&state).await;
        Ok(s)
    }

    /// Settings' Remove permission: the system's password prompt is the confirmation.
    #[tauri::command]
    pub async fn sandbox_permission_remove(state: AppStateRef<'_>) -> IpcResult<SandboxPermission> {
        let s = blocking(|| super::remove(&Paths::default())).await?;
        restart_networked(&state).await;
        Ok(s)
    }

    /// The dialog's Not now while the system waits for the password.
    #[tauri::command]
    pub async fn sandbox_permission_cancel() -> IpcResult<()> {
        super::cancel();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper runs share the module's cancel flag and one-at-a-time lock: these tests
    /// take turns.
    #[cfg(unix)]
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|p| p.into_inner())
    }

    struct Fixture {
        dir: PathBuf,
        paths: Paths,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("almend-sp-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let paths = Paths {
                restriction: dir.join("restrict"),
                pkexec: dir.join("pkexec"),
                allow_helper: dir.join("allow"),
                remove_helper: dir.join("remove"),
                shipped: dir.join("shipped"),
                installed: dir.join("installed"),
            };
            Self { dir, paths }
        }
        fn write(&self, p: &Path, s: &str) {
            std::fs::write(p, s).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn each_state_of_the_rule() {
        let f = Fixture::new("states");
        let p = &f.paths;
        // No restriction (22.04, Debian, or the switch off): not needed.
        assert_eq!(status(p), SandboxPermission::NotNeeded);
        f.write(&p.restriction, "0\n");
        assert_eq!(status(p), SandboxPermission::NotNeeded);
        // Restricted, but no helpers: an AppImage or tarball.
        f.write(&p.restriction, "1\n");
        assert_eq!(status(p), SandboxPermission::NoPackage);
        f.write(&p.allow_helper, "#!/bin/sh\n");
        f.write(&p.remove_helper, "#!/bin/sh\n");
        f.write(&p.shipped, "profile v1\n");
        assert_eq!(status(p), SandboxPermission::NotAllowed);
        // Agreed: the installed copy is the shipped one.
        f.write(&p.installed, "profile v1\n");
        assert!(matches!(status(p), SandboxPermission::Allowed { since_ms } if since_ms > 0));
        // A new version ships a different rule, and postinst didn't refresh it.
        f.write(&p.shipped, "profile v2, wider\n");
        assert_eq!(status(p), SandboxPermission::NeedsReview);
    }

    #[test]
    fn not_needed_off_linux() {
        if cfg!(target_os = "linux") {
            return;
        }
        let f = Fixture::new("nolinux");
        f.write(&f.paths.restriction, "1\n");
        assert_eq!(status(&f.paths), SandboxPermission::NotNeeded);
    }

    #[test]
    fn helper_and_pkexec_exits_name_the_cause() {
        assert_eq!(Failure::from_exit(Some(126), false), Failure::Cancelled);
        assert_eq!(Failure::from_exit(Some(127), false), Failure::NoPassword);
        assert_eq!(Failure::from_exit(Some(10), false), Failure::NoPackage);
        assert_eq!(Failure::from_exit(Some(11), false), Failure::TooOld);
        assert_eq!(Failure::from_exit(Some(12), false), Failure::NotRunning);
        assert_eq!(Failure::from_exit(Some(13), false), Failure::DidntLoad);
        assert_eq!(Failure::from_exit(Some(13), true), Failure::StillLoaded);
        assert!(
            Failure::StillLoaded
                .message()
                .contains("still has it loaded")
        );
        assert!(matches!(
            Failure::from_exit(Some(3), false),
            Failure::Other(_)
        ));
        assert_eq!(Failure::Cancelled.message(), "Nothing was changed.");
        // The dialog's wording, from the Design System.
        assert!(
            Failure::DidntLoad
                .message()
                .contains("AppArmor didn't load it")
        );
        assert!(
            Failure::NoPassword
                .message()
                .contains("no way to ask for your password here")
        );
        assert!(
            Failure::NoPackage
                .message()
                .contains("reinstall Almend's .deb")
        );
        assert!(Failure::TooOld.message().contains("too old for it"));
    }

    #[test]
    #[cfg(unix)]
    fn a_missing_pkexec_or_helper_never_runs_anything() {
        let _turn = serial();
        let f = Fixture::new("missing");
        assert_eq!(allow(&f.paths), Err(Failure::NoPassword));
        f.write(&f.paths.pkexec, "#!/bin/sh\nexit 0\n");
        assert_eq!(allow(&f.paths), Err(Failure::NoPackage));
    }

    #[test]
    #[cfg(unix)]
    fn not_now_stops_a_helper_waiting_for_the_password() {
        let _turn = serial();
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new("cancel");
        // A stand-in pkexec that waits, like a password prompt nobody answers.
        f.write(&f.paths.pkexec, "#!/bin/sh\nsleep 30\n");
        std::fs::set_permissions(&f.paths.pkexec, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.write(&f.paths.allow_helper, "#!/bin/sh\n");
        let paths = f.paths.clone();
        let started = std::time::Instant::now();
        let waiting = std::thread::spawn(move || allow(&paths));
        std::thread::sleep(std::time::Duration::from_millis(300));
        cancel();
        assert_eq!(waiting.join().unwrap(), Err(Failure::Cancelled));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "stopped, not waited out"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_not_now_from_an_earlier_prompt_doesnt_cancel_the_next() {
        let _turn = serial();
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new("late-cancel");
        // A Not now left over from an earlier prompt; this one succeeds.
        f.write(&f.paths.pkexec, "#!/bin/sh\nexit 0\n");
        std::fs::set_permissions(&f.paths.pkexec, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.write(&f.paths.allow_helper, "#!/bin/sh\n");
        cancel();
        assert!(allow(&f.paths).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn pkexec_runs_exactly_the_fixed_helper_and_nothing_else() {
        let _turn = serial();
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new("argv");
        let log = f.dir.join("argv");
        // A stand-in pkexec that records its arguments and exits like a cancelled prompt.
        f.write(
            &f.paths.pkexec,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\nexit 126\n",
                log.display()
            ),
        );
        std::fs::set_permissions(&f.paths.pkexec, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.write(&f.paths.allow_helper, "#!/bin/sh\n");
        assert_eq!(allow(&f.paths), Err(Failure::Cancelled));
        let argv = std::fs::read_to_string(&log).unwrap();
        assert_eq!(argv.trim(), f.paths.allow_helper.display().to_string());
    }
}

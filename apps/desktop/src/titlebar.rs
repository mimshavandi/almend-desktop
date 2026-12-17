//! The overlay title bar's double-click on macOS (#1046).
//!
//! The title bar is the app's own (`titleBarStyle: Overlay`), so macOS doesn't act on a
//! double-click there; the app does, the way the system does: it follows System Settings ›
//! Desktop & Dock › "Double-click a window's title bar to", stored as `AppleActionOnDoubleClick`
//! in the global defaults (`Maximize` = zoom, `Minimize`, `None`; unset means zoom). Tauri's own
//! double-click handler can only zoom, so the UI doesn't use it here.

use crate::error::{IpcError, IpcResult};

/// What a double-click on the title bar does.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Zoom,
    Minimize,
    Nothing,
}

/// The action for the value of `AppleActionOnDoubleClick` (`None`: the key isn't set, which is
/// the system default, zoom). Any other value is read as zoom too, as macOS reads it.
#[cfg(any(target_os = "macos", test))]
fn action_for(setting: Option<&str>) -> Action {
    match setting.map(str::trim) {
        Some("Minimize") => Action::Minimize,
        Some("None") => Action::Nothing,
        _ => Action::Zoom,
    }
}

/// How long `defaults` may take; it answers in milliseconds, so a wait this long means it's stuck.
#[cfg(target_os = "macos")]
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Reads the person's current choice, so a change in System Settings applies at once. `None`:
/// the key isn't set (the system default). The wait and the output read are both capped.
#[cfg(target_os = "macos")]
fn read_setting() -> Result<Option<String>, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleActionOnDoubleClick"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("couldn't run defaults: {e}"))?;
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > READ_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("defaults didn't answer in time".to_owned());
            }
            None => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    // `defaults read` exits non-zero when the key isn't set.
    if !status.success() {
        return Ok(None);
    }
    let mut value = String::new();
    if let Some(out) = child.stdout.take() {
        // A setting's name is a few letters; read no more than that.
        out.take(256)
            .read_to_string(&mut value)
            .map_err(|e| e.to_string())?;
    }
    Ok(Some(value.trim().to_owned()))
}

/// Does what the system setting says: zoom (or restore a zoomed window), minimise, or nothing.
#[tauri::command]
pub async fn titlebar_double_click(window: tauri::Window) -> IpcResult<()> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        Err(IpcError::invalid(
            "the overlay title bar is only used on macOS",
        ))
    }
    #[cfg(target_os = "macos")]
    {
        let read_err = |e: String| {
            tracing::warn!("title bar double-click: couldn't read the setting: {e}");
            IpcError::new("window", "Couldn't read the double-click setting.")
        };
        let setting = tauri::async_runtime::spawn_blocking(read_setting)
            .await
            .map_err(|e| read_err(e.to_string()))?
            .map_err(read_err)?;
        let window_err = |e: tauri::Error| {
            tracing::warn!("title bar double-click: {e}");
            IpcError::new("window", "Couldn't change the window.")
        };
        match action_for(setting.as_deref()) {
            Action::Zoom if window.is_maximized().map_err(window_err)? => {
                window.unmaximize().map_err(window_err)
            }
            Action::Zoom => window.maximize().map_err(window_err),
            Action::Minimize => window.minimize().map_err(window_err),
            Action::Nothing => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_system_setting() {
        assert_eq!(action_for(Some("Maximize")), Action::Zoom);
        assert_eq!(action_for(Some("Minimize\n")), Action::Minimize);
        assert_eq!(action_for(Some("None")), Action::Nothing);
    }

    #[test]
    fn zooms_when_the_setting_is_unset() {
        assert_eq!(action_for(None), Action::Zoom);
    }

    /// The real `defaults` call answers (a value or "not set"); it neither fails nor hangs.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_setting_from_the_system() {
        let setting = read_setting().expect("defaults answers");
        if let Some(v) = setting {
            assert!(!v.is_empty() && v.len() <= 256);
        }
    }
}

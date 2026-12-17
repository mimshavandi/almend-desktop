//! The overlay title bar's double-click on macOS (#1046).
//!
//! The title bar is the app's own (`titleBarStyle: Overlay`), so macOS doesn't act on a
//! double-click there; the app does, the way the system does: it follows System Settings ›
//! Desktop & Dock › "Double-click a window's title bar to", stored as `AppleActionOnDoubleClick`
//! in the global defaults (`Maximize` = zoom, `Minimize`, `None`; unset means zoom). Tauri's own
//! double-click handler can only zoom, so the UI doesn't use it here.

use crate::error::{IpcError, IpcResult};

/// What a double-click on the title bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Zoom,
    Minimize,
    Nothing,
}

/// The action for the value of `AppleActionOnDoubleClick` (`None`: the key isn't set, which is
/// the system default, zoom). Any other value is read as zoom too, as macOS reads it.
fn action_for(setting: Option<&str>) -> Action {
    match setting.map(str::trim) {
        Some("Minimize") => Action::Minimize,
        Some("None") => Action::Nothing,
        _ => Action::Zoom,
    }
}

/// Reads the person's current choice, so a change in System Settings applies at once.
#[cfg(target_os = "macos")]
fn read_setting() -> Option<String> {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleActionOnDoubleClick"])
        .output()
        .ok()?;
    // `defaults read` exits non-zero when the key isn't set.
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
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
        let setting = tauri::async_runtime::spawn_blocking(read_setting)
            .await
            .map_err(|e| IpcError::new("window", format!("couldn't read the setting: {e}")))?;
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
}

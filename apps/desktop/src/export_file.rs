//! Saving an export the person asked for (memories, activity): where, chosen in the
//! system's save dialog, and written readable by them only.

use crate::error::{IpcError, IpcResult};

/// Asks where to save. `None` when the person cancelled.
pub(crate) async fn ask_save_path(
    app: &tauri::AppHandle,
    window: &tauri::Window,
    title: &str,
    file_name: &str,
    kind: &str,
    extensions: &[&str],
) -> IpcResult<Option<std::path::PathBuf>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(file_name)
        .add_filter(kind, extensions)
        .set_parent(window)
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        IpcError::new(
            "internal",
            "The save dialog closed unexpectedly. Try again.",
        )
    })?;
    let Some(path) = picked else {
        return Ok(None);
    };
    path.into_path()
        .map(Some)
        .map_err(|_| IpcError::invalid("That isn't a place on this computer."))
}

/// An export holds the person's own content: readable by them only, where the system allows.
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut file = o.open(path)?;
    // The mode above only applies to a file made now: one picked from an earlier export
    // keeps whatever it had, so it is set again.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_file_that_already_exists_is_made_private_too() {
        let dir = std::env::temp_dir().join(format!("almend-export-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.json");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }
}

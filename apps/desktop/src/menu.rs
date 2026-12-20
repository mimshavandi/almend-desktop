//! The macOS menu bar's **Chat › Stop everything** (`⇧⌘.`, #1252). Windows and Linux have no
//! menu bar: their Stop everything is the toolbar button and `Ctrl+Shift+.`, handled by the
//! page.
//!
//! The menu item runs nothing itself. It asks the page, which runs the same command as its
//! button and shows the result, so there is one path and one toast.

use std::sync::Mutex;
use tauri::ipc::Channel;

/// Where a request from the menu goes: the page's subscription (`stop_everything_watch`).
#[derive(Default)]
pub struct StopRequests(Mutex<Option<Channel<()>>>);

impl StopRequests {
    pub fn set(&self, channel: Channel<()>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(channel);
    }

    /// Asks the page to stop everything. Without a page listening, nothing happens: there
    /// is no window to show a result in.
    pub fn ask(&self) {
        if let Some(c) = self.0.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = c.send(());
        }
    }
}

/// The id of the menu item.
#[cfg(target_os = "macos")]
const STOP_EVERYTHING: &str = "stop-everything";

/// Adds the **Chat** menu to the standard menu bar. An error is the app's to show: the
/// menu is the only way to reach Stop everything from the keyboard on a Mac while the
/// page has no focus.
#[cfg(target_os = "macos")]
pub fn install(app: &tauri::App) -> tauri::Result<()> {
    use tauri::Manager;
    use tauri::menu::{Menu, MenuItem, MenuItemKind, Submenu};
    let handle = app.handle();
    let menu = Menu::default(handle)?;
    let stop = MenuItem::with_id(
        handle,
        STOP_EVERYTHING,
        "Stop everything",
        true,
        Some("CmdOrCtrl+Shift+Period"),
    )?;
    let chat = Submenu::with_items(handle, "Chat", true, &[&stop])?;
    // Before Window and Help, as Mac apps put their own menus.
    let window = menu.items()?.iter().position(
        |i| matches!(i, MenuItemKind::Submenu(s) if s.text().is_ok_and(|t| t == "Window")),
    );
    match window {
        Some(at) => menu.insert(&chat, at)?,
        None => menu.append(&chat)?,
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id().as_ref() == STOP_EVERYTHING {
            app.state::<StopRequests>().ask();
        }
    });
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(_app: &tauri::App) -> tauri::Result<()> {
    Ok(())
}

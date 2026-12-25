//! The macOS menu bar's **Chat › Stop everything** (`⇧⌘.`, #1252) and **Close Window** (`⌘W`,
//! #1467). Windows and Linux have no menu bar: their Stop everything is the toolbar button and
//! `Ctrl+Shift+.`, and `Ctrl+W` on an artifact tab is handled by the page.
//!
//! The menu items run nothing themselves. They ask the page, which runs the same command as its
//! button and shows the result, so there is one path and one toast. Close Window asks first
//! because ⌘W is taken by the menu before the page sees it: the page closes the artifact tab it
//! has focus in, and otherwise closes the window.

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

/// Where a ⌘W from the menu goes: the page's subscription (`close_window_watch`).
#[derive(Default)]
pub struct CloseRequests(Mutex<Option<Channel<()>>>);

impl CloseRequests {
    pub fn set(&self, channel: Channel<()>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(channel);
    }

    /// Asks the page what ⌘W does. `false` when no page can answer (it never subscribed, or
    /// is gone): the caller then closes the window itself, as the default item did.
    pub fn ask(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|c| c.send(()).is_ok())
    }
}

/// The ids of the menu items.
#[cfg(target_os = "macos")]
const STOP_EVERYTHING: &str = "stop-everything";
#[cfg(target_os = "macos")]
const CLOSE_WINDOW: &str = "close-window";

/// Whether a menu item's text is the default **Close Window** (the text carries a mnemonic
/// marker on some platforms). Only the macOS menu uses it; the tests run it everywhere.
#[cfg(any(target_os = "macos", test))]
fn is_close_window(text: &str) -> bool {
    text.replace('&', "") == "Close Window"
}

/// Adds the **Chat** menu to the standard menu bar and puts our own **Close Window** where the
/// default two were (File and Window, both `⌘W`). An error is the app's to show: the menu is the
/// only way to reach Stop everything from the keyboard on a Mac while the page has no focus, and
/// without our item ⌘W would close the window under an artifact tab.
#[cfg(target_os = "macos")]
pub fn install(handle: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    use tauri::menu::{Menu, MenuItem, MenuItemKind, Submenu};
    let menu = Menu::default(handle)?;
    let mut replaced = 0;
    for kind in menu.items()? {
        let MenuItemKind::Submenu(sub) = kind else {
            continue;
        };
        for (at, item) in sub.items()?.iter().enumerate() {
            let MenuItemKind::Predefined(p) = item else {
                continue;
            };
            if !is_close_window(&p.text()?) {
                continue;
            }
            let ours = MenuItem::with_id(
                handle,
                CLOSE_WINDOW,
                "Close Window",
                true,
                Some("CmdOrCtrl+W"),
            )?;
            sub.remove(item)?;
            sub.insert(&ours, at)?;
            replaced += 1;
        }
    }
    if replaced == 0 {
        return Err("the default menu has no Close Window item to replace".into());
    }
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
    handle.set_menu(menu)?;
    handle.on_menu_event(|app, event| match event.id().as_ref() {
        STOP_EVERYTHING => app.state::<StopRequests>().ask(),
        CLOSE_WINDOW => {
            if !app.state::<CloseRequests>().ask()
                && let Some(w) = app.get_webview_window("main")
                && let Err(e) = w.close()
            {
                tracing::warn!("closing the window failed: {e}");
            }
        }
        _ => {}
    });
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(_handle: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_window_is_told_from_the_other_default_items() {
        assert!(is_close_window("Close Window"));
        assert!(is_close_window("C&lose Window"));
        assert!(!is_close_window("Close"));
        assert!(!is_close_window("Minimize"));
    }

    #[test]
    fn a_close_request_with_no_page_listening_is_left_to_the_caller() {
        assert!(!CloseRequests::default().ask());
    }

    #[test]
    fn a_close_request_goes_to_the_page_that_subscribed() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = Arc::new(AtomicUsize::new(0));
        let seen = asked.clone();
        let requests = CloseRequests::default();
        requests.set(Channel::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        assert!(requests.ask());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }
}

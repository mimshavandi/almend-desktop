//! Applies [`crate::window_fit`] to the real main window (#172): reads the monitors' work
//! areas, places the hidden window before showing it, follows its normal (not maximised)
//! frame while it moves, and saves it when the window closes or the app quits.

use crate::state::AppState;
use crate::window_fit::{self, Decorations, Rect, Saved, Screen};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow, WebviewWindowBuilder, Window,
    WindowEvent,
};

pub const MAIN: &str = "main";

/// What to save for the main window, kept up to date while it moves and resizes: its last
/// normal (not maximised or minimised) frame, and whether it is maximised now. Saving then
/// needs no window, which on macOS is already gone by the time the app quits (⌘Q).
#[derive(Default)]
pub struct Tracker(Mutex<Option<Saved>>);

impl Tracker {
    fn get(&self) -> Option<Saved> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    fn set(&self, s: Saved) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(s);
    }
}

fn screens<R: Runtime>(w: &WebviewWindow<R>) -> tauri::Result<(Vec<Screen>, usize)> {
    let monitors = w.available_monitors()?;
    let to_screen = |m: &tauri::Monitor| {
        let a = m.work_area();
        Screen {
            name: m.name().cloned(),
            work_area: Rect {
                x: a.position.x,
                y: a.position.y,
                w: a.size.width,
                h: a.size.height,
            },
            scale: m.scale_factor(),
        }
    };
    let list: Vec<Screen> = monitors.iter().map(to_screen).collect();
    // Where a new window would open: the monitor it was created on, else the primary.
    let here = w
        .current_monitor()?
        .or(w.primary_monitor()?)
        .and_then(|m| list.iter().position(|s| s.name.as_ref() == m.name()))
        .unwrap_or(0);
    Ok((list, here))
}

fn frame<R: Runtime>(w: &WebviewWindow<R>) -> tauri::Result<Rect> {
    let p = w.outer_position()?;
    let s = w.outer_size()?;
    Ok(Rect {
        x: p.x,
        y: p.y,
        w: s.width,
        h: s.height,
    })
}

/// Tauri's `freezePrototype` script, verbatim: `scripts/freeze_prototype.js` in the tauri crate,
/// version 2.11.6 (Apache-2.0 OR MIT). Tauri's setting is off because WebView2 also ran it in
/// Windows artifact frames, where it broke ordinary code; the app adds it to the main webview
/// itself (threat model S3).
pub const FREEZE_PROTOTYPE_SCRIPT: &str =
    "// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

Object.freeze(Object.prototype)
";

/// Webviews that get [`FREEZE_PROTOTYPE_SCRIPT`]. Every webview a capability names must be here
/// (a test checks it). Artifact webviews have no capability and don't get it.
pub const FROZEN_WEBVIEWS: &[&str] = &[MAIN];

/// Creates the main window hidden, places it, then shows it (#195). The window is
/// `create: false` in every config, so Tauri doesn't build it before setup: it would
/// load the page while the database opens, and a later placement would undo any resize
/// made meanwhile. Here nothing can resize it, and the page can't load, before it is placed.
///
/// A failure to read the monitors is logged and the window is shown where the OS put
/// it: it must still appear. A failure to create it is an error.
///
/// `state` is `None` when the window opens before the database does (the one-time encryption
/// of a database made before it, or a start that can't open it): the window is then placed
/// without the saved position, and a later call with the state finds it open and puts it
/// where it was.
pub fn open<R: Runtime>(app: &tauri::AppHandle<R>, state: Option<&AppState>) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(MAIN) {
        // Opened early (without the saved position): once the database is open it goes
        // where it was.
        if state.is_some()
            && let Err(e) = place(&w, state)
        {
            tracing::warn!("could not put the window back where it was: {e}");
        }
        return Ok(());
    }
    let Some(config) = app.config().app.windows.iter().find(|w| w.label == MAIN) else {
        return Err(tauri::Error::WindowNotFound);
    };
    let w = WebviewWindowBuilder::from_config(app, config)?
        .initialization_script(FREEZE_PROTOTYPE_SCRIPT)
        .visible(false)
        .build()?;
    if let Err(e) = place(&w, state) {
        tracing::warn!("could not fit the window to the screen: {e}");
    }
    if let Err(e) = w.show().and_then(|()| w.set_focus()) {
        tracing::warn!("could not show the window: {e}");
    }
    Ok(())
}

fn place<R: Runtime>(w: &WebviewWindow<R>, state: Option<&AppState>) -> Result<(), String> {
    let saved = state.and_then(|state| {
        state
            .db()
            .map_err(|e| e.message)
            .and_then(|db| crate::settings::load_window(&db).map_err(|e| e.to_string()))
            .unwrap_or_else(|e| {
                tracing::warn!("could not read the saved window position: {e}");
                None
            })
    });
    let (list, here) = screens(w).map_err(|e| e.to_string())?;
    let outer = w.outer_size().map_err(|e| e.to_string())?;
    let inner = w.inner_size().map_err(|e| e.to_string())?;
    let deco = Decorations {
        w: outer.width.saturating_sub(inner.width),
        h: outer.height.saturating_sub(inner.height),
    };
    let Some(p) = window_fit::place(&list, here, saved.as_ref(), deco) else {
        return Err("no monitors reported".into());
    };
    let f = p.frame;
    #[cfg(debug_assertions)]
    tracing::info!(
        "window: {:?} on {:?} (work area {:?}, scale {}), saved {:?}",
        p,
        list[p.screen].name,
        list[p.screen].work_area,
        list[p.screen].scale,
        saved
    );
    // Move first, then size, then move again: crossing to a monitor with another scale
    // makes Windows rescale the window, so it is sized where it ends up (and the second
    // move fixes the position if the resize shifted it).
    let at = PhysicalPosition::new(f.x, f.y);
    w.set_position(at).map_err(|e| e.to_string())?;
    w.set_size(PhysicalSize::new(
        f.w.saturating_sub(deco.w),
        f.h.saturating_sub(deco.h),
    ))
    .map_err(|e| e.to_string())?;
    w.set_position(at).map_err(|e| e.to_string())?;
    if let (Some(t), Some(s)) = (
        w.try_state::<Tracker>(),
        window_fit::save(f, p.maximized, &list),
    ) {
        t.set(s);
    }
    if p.maximized {
        w.maximize().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Follows the main window's normal frame; saves on close.
pub fn on_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != MAIN {
        return;
    }
    let Some(w) = window.get_webview_window(MAIN) else {
        return;
    };
    match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            let Some(t) = w.try_state::<Tracker>() else {
                return;
            };
            let maximized = w.is_maximized().unwrap_or(false);
            if w.is_minimized().unwrap_or(false) {
                return;
            }
            if maximized {
                // Keep the frame it restores to; only the flag changes.
                if let Some(mut s) = t.get() {
                    s.maximized = true;
                    t.set(s);
                }
            } else if let (Ok(f), Ok((list, _))) = (frame(&w), screens(&w))
                && let Some(s) = window_fit::save(f, false, &list)
            {
                t.set(s);
            }
        }
        WindowEvent::CloseRequested { .. } => persist(window.app_handle()),
        _ => {}
    }
}

/// How long a save waits for the database. Past it the save is given up with a warning: the
/// window's place is not worth a hung app (#1083).
const SAVE_WAIT: Duration = Duration::from_secs(2);

/// What the save at quit may wait: it holds up the exit, so it is shorter.
const QUIT_WAIT: Duration = Duration::from_secs(1);

/// Writes `saved`, waiting at most `wait` for the database. Whether it was written.
fn write(state: &AppState, saved: &Saved, wait: Duration) -> bool {
    match state.db_within(wait) {
        Ok(Some(db)) => match crate::settings::save_window(&db, saved) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("could not save the window position: {e}");
                false
            }
        },
        Ok(None) => {
            tracing::warn!("could not save the window position: the database stayed busy");
            false
        }
        Err(e) => {
            tracing::warn!("could not save the window position: {}", e.message);
            false
        }
    }
}

/// Saves on a thread of its own, and returns at once. The window's event loop calls this, and
/// it must never wait for the database, which a long query or a stuck task can hold.
fn write_in_background(state: Arc<AppState>, saved: Saved) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("window-save".into())
        .spawn(move || {
            write(&state, &saved, SAVE_WAIT);
        })
        .map(drop)
}

fn pending<R: Runtime>(app: &tauri::AppHandle<R>) -> Option<(Arc<AppState>, Saved)> {
    let t = app.try_state::<Tracker>()?;
    let state = app.try_state::<Arc<AppState>>()?;
    Some((Arc::clone(&*state), t.get()?))
}

/// Saves what the tracker holds, without waiting: for when the window closes or the app is
/// asked to quit, on the thread that runs the UI.
pub fn persist<R: Runtime>(app: &tauri::AppHandle<R>) {
    let Some((state, saved)) = pending(app) else {
        return;
    };
    if let Err(e) = write_in_background(state, saved) {
        tracing::warn!("could not save the window position: {e}");
    }
}

/// The last save, as the app exits: nothing runs after it, so it waits (at most
/// [`QUIT_WAIT`]) for the database instead of leaving a thread behind.
pub fn persist_at_exit<R: Runtime>(app: &tauri::AppHandle<R>) {
    if let Some((state, saved)) = pending(app) {
        write(&state, &saved, QUIT_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn saved() -> Saved {
        Saved {
            monitor: Some("Built-in".into()),
            x: 10.0,
            y: 20.0,
            w: 900.0,
            h: 700.0,
            maximized: false,
            origin: Some((0, 0)),
        }
    }

    /// #1083: the main thread was stuck in the window's save, waiting for the database that
    /// other threads held. The save now runs on its own thread and gives up after a bound.
    #[test]
    fn saving_does_not_wait_for_a_busy_database_and_lands_when_it_frees() {
        let state = Arc::new(AppState::in_memory().unwrap());
        let busy = state.db().unwrap();
        let started = Instant::now();
        write_in_background(Arc::clone(&state), saved()).unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "the caller waited {:?}",
            started.elapsed()
        );
        drop(busy);
        for _ in 0..200 {
            if crate::settings::load_window(&state.db().unwrap())
                .unwrap()
                .is_some()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            crate::settings::load_window(&state.db().unwrap()).unwrap(),
            Some(saved())
        );
    }

    #[test]
    fn a_save_that_cannot_get_the_database_gives_up_in_time() {
        let state = Arc::new(AppState::in_memory().unwrap());
        let (held, release) = std::sync::mpsc::channel::<()>();
        let (taken, wait_taken) = std::sync::mpsc::channel::<()>();
        let holder = Arc::clone(&state);
        let t = std::thread::spawn(move || {
            let _db = holder.db().unwrap();
            taken.send(()).unwrap();
            let _ = release.recv();
        });
        wait_taken.recv().unwrap();
        let started = Instant::now();
        assert!(!write(&state, &saved(), Duration::from_millis(100)));
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(100) && took < Duration::from_secs(2),
            "{took:?}"
        );
        held.send(()).unwrap();
        t.join().unwrap();
        assert!(write(&state, &saved(), Duration::from_millis(100)));
    }
}

//! Files dragged onto the window (#2053; design: ChatFileDrop). The window's own drag and drop
//! takes the drop, so the page never gets the files or their paths: the page is told only where
//! the pointer is and how many files there are, and answers with the drop's token when the drop
//! landed on the chat. The paths stay here until then, for at most [`HOLD`], and are attached
//! through the same [`crate::chat_files::add_with`] as the picker's. A drop that landed anywhere
//! else, or on a chat that can't take files, is let go at once ([`FileDrops::release`]).

use serde::Serialize;
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::DragDropEvent;

/// How long a drop's paths wait for the page to attach them.
pub const HOLD: Duration = Duration::from_secs(30);

/// A token the page can't guess: 53 random bits (a JavaScript number holds them exactly), never 0.
/// std's hasher keys come from the OS random source, so no extra dependency is needed.
fn new_token() -> u64 {
    let n =
        std::collections::hash_map::RandomState::new().hash_one(Instant::now()) & ((1 << 53) - 1);
    n.max(1)
}

/// What the page is told about a drag. Positions are in CSS pixels from the webview's top left.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileDrag {
    Enter {
        count: usize,
        x: f64,
        y: f64,
    },
    Over {
        x: f64,
        y: f64,
    },
    Leave,
    /// The files were let go. `token` attaches them ([`FileDrops::take`]); the next drag
    /// replaces them.
    Drop {
        token: u64,
        count: usize,
        x: f64,
        y: f64,
    },
}

type Watcher = Arc<dyn Fn(FileDrag) -> bool + Send + Sync>;

/// The last drop's paths, held for the page to attach, and the page's subscription.
#[derive(Clone, Default)]
pub struct FileDrops {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    watcher: Option<Watcher>,
    dropped: Option<Held>,
}

struct Held {
    token: u64,
    paths: Vec<PathBuf>,
    at: Instant,
}

impl FileDrops {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The page's subscription; a newer one replaces it.
    pub fn watch(&self, watcher: Watcher) {
        self.lock().watcher = Some(watcher);
    }

    /// Follows one window event. `scale` turns the event's physical pixels into CSS pixels.
    pub fn on_event(&self, event: &DragDropEvent, scale: f64) {
        let css = |p: &tauri::PhysicalPosition<f64>| (p.x / scale, p.y / scale);
        let mut inner = self.lock();
        let out = match event {
            DragDropEvent::Enter { paths, position } => {
                // A new drag: an older drop that was never attached is let go.
                inner.dropped = None;
                let (x, y) = css(position);
                FileDrag::Enter {
                    count: paths.len(),
                    x,
                    y,
                }
            }
            DragDropEvent::Over { position } => {
                let (x, y) = css(position);
                FileDrag::Over { x, y }
            }
            DragDropEvent::Drop { paths, position } => {
                let token = new_token();
                inner.dropped = Some(Held {
                    token,
                    paths: paths.clone(),
                    at: Instant::now(),
                });
                let (x, y) = css(position);
                FileDrag::Drop {
                    token,
                    count: paths.len(),
                    x,
                    y,
                }
            }
            DragDropEvent::Leave => FileDrag::Leave,
            _ => return,
        };
        let watcher = inner.watcher.clone();
        drop(inner);
        if let Some(w) = watcher
            && !w(out)
        {
            // The page went away (reloaded): it subscribes again when it comes back.
            let mut inner = self.lock();
            if inner.watcher.as_ref().is_some_and(|x| Arc::ptr_eq(x, &w)) {
                inner.watcher = None;
            }
        }
    }

    /// The paths of the drop `token`, once: a second call, a call after a newer drag or one
    /// [`HOLD`] after the drop gets `None`.
    pub fn take(&self, token: u64) -> Option<Vec<PathBuf>> {
        self.take_at(token, Instant::now())
    }

    fn take_at(&self, token: u64, now: Instant) -> Option<Vec<PathBuf>> {
        let mut inner = self.lock();
        let held = inner
            .dropped
            .take_if(|h| h.token == token || now.duration_since(h.at) >= HOLD)?;
        (held.token == token && now.duration_since(held.at) < HOLD).then_some(held.paths)
    }

    /// Lets the drop `token` go without attaching it: it landed off the chat, or the chat can't
    /// take files. Another token changes nothing.
    pub fn release(&self, token: u64) {
        self.lock().dropped.take_if(|h| h.token == token);
    }
}

/// The main window's drag events (`Builder::on_window_event`).
pub fn on_window_event<R: tauri::Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    use tauri::Manager;
    let tauri::WindowEvent::DragDrop(e) = event else {
        return;
    };
    if window.label() != crate::window_state::MAIN {
        return;
    }
    let Some(drops) = window.try_state::<FileDrops>() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    drops.on_event(e, scale);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::PhysicalPosition;

    fn at(x: f64, y: f64) -> PhysicalPosition<f64> {
        PhysicalPosition { x, y }
    }

    fn watched() -> (FileDrops, Arc<Mutex<Vec<FileDrag>>>) {
        let d = FileDrops::default();
        let seen = Arc::new(Mutex::new(vec![]));
        let s = seen.clone();
        d.watch(Arc::new(move |ev| {
            s.lock().unwrap().push(ev);
            true
        }));
        (d, seen)
    }

    #[test]
    fn the_page_gets_positions_and_counts_never_paths() {
        let (d, seen) = watched();
        let paths = vec![
            PathBuf::from("/Users/x/secret/a.pdf"),
            PathBuf::from("/b.csv"),
        ];
        d.on_event(
            &DragDropEvent::Enter {
                paths: paths.clone(),
                position: at(200.0, 100.0),
            },
            2.0,
        );
        d.on_event(
            &DragDropEvent::Over {
                position: at(220.0, 110.0),
            },
            2.0,
        );
        d.on_event(
            &DragDropEvent::Drop {
                paths: paths.clone(),
                position: at(220.0, 110.0),
            },
            2.0,
        );
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 3);
        assert_eq!(
            seen[..2],
            [
                FileDrag::Enter {
                    count: 2,
                    x: 100.0,
                    y: 50.0
                },
                FileDrag::Over { x: 110.0, y: 55.0 },
            ]
        );
        let FileDrag::Drop { token, count, x, y } = seen[2] else {
            panic!("{:?}", seen[2]);
        };
        assert_eq!((count, x, y), (2, 110.0, 55.0));
        let json = serde_json::to_string(&seen).unwrap();
        assert!(!json.contains("secret") && !json.contains(".pdf"), "{json}");
        assert_eq!(d.take(token), Some(paths));
    }

    /// Drops one file and returns the token the page was given.
    fn drop_one(d: &FileDrops, seen: &Mutex<Vec<FileDrag>>) -> u64 {
        d.on_event(
            &DragDropEvent::Drop {
                paths: vec![PathBuf::from("/a.csv")],
                position: at(0.0, 0.0),
            },
            1.0,
        );
        match seen.lock().unwrap().last() {
            Some(FileDrag::Drop { token, .. }) => *token,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tokens_are_random_and_fit_a_javascript_number() {
        let (d, seen) = watched();
        let tokens: std::collections::HashSet<u64> = (0..50).map(|_| drop_one(&d, &seen)).collect();
        assert_eq!(tokens.len(), 50, "no token repeats");
        assert!(tokens.iter().all(|t| *t > 0 && *t < 1 << 53));
        assert!(tokens.iter().any(|t| *t > 1 << 32), "not a counter");
    }

    #[test]
    fn a_drop_is_let_go_after_the_hold_or_when_the_page_releases_it() {
        let (d, seen) = watched();
        let t = drop_one(&d, &seen);
        let later = Instant::now() + HOLD;
        assert_eq!(d.take_at(t, later), None, "held no longer than HOLD");
        assert!(d.lock().dropped.is_none(), "and the paths are gone");

        let t = drop_one(&d, &seen);
        d.release(t.wrapping_add(1));
        assert!(d.lock().dropped.is_some(), "another token changes nothing");
        d.release(t);
        assert!(d.lock().dropped.is_none());
        assert_eq!(d.take(t), None);
    }

    #[test]
    fn a_drop_is_taken_once_and_a_new_drag_lets_it_go() {
        let (d, seen) = watched();
        let t = drop_one(&d, &seen);
        assert_eq!(
            d.take(t.wrapping_add(1)),
            None,
            "a token that was never given"
        );
        assert!(d.take(t).is_some(), "a wrong token doesn't let the drop go");
        assert_eq!(d.take(t), None, "taken twice");

        let t = drop_one(&d, &seen);
        d.on_event(
            &DragDropEvent::Enter {
                paths: vec![],
                position: at(0.0, 0.0),
            },
            1.0,
        );
        assert_eq!(d.take(t), None, "a newer drag replaced the drop");
        d.on_event(&DragDropEvent::Leave, 1.0);
    }

    #[test]
    fn a_page_that_went_away_is_unsubscribed() {
        let d = FileDrops::default();
        let calls = Arc::new(Mutex::new(0));
        let c = calls.clone();
        d.watch(Arc::new(move |_| {
            *c.lock().unwrap() += 1;
            false
        }));
        d.on_event(&DragDropEvent::Leave, 1.0);
        d.on_event(&DragDropEvent::Leave, 1.0);
        assert_eq!(*calls.lock().unwrap(), 1);
    }
}

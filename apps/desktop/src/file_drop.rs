//! Files dragged onto the window (#2053; design: ChatFileDrop). The window's own drag and drop
//! takes the drop, so the page never gets the files or their paths: the page is told only where
//! the pointer is and how many files there are, and answers with the drop's token when the drop
//! landed on the chat. The paths stay here until then, and are attached through the same
//! [`crate::chat_files::add_with`] as the picker's.

use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::DragDropEvent;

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
#[derive(Default)]
pub struct FileDrops {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    watcher: Option<Watcher>,
    dropped: Option<(u64, Vec<PathBuf>)>,
    next: u64,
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
                inner.next += 1;
                let token = inner.next;
                inner.dropped = Some((token, paths.clone()));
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

    /// The paths of the drop `token`, once: a second call, or a call after a newer drag, gets
    /// `None`.
    pub fn take(&self, token: u64) -> Option<Vec<PathBuf>> {
        let mut inner = self.lock();
        match &inner.dropped {
            Some((t, _)) if *t == token => inner.dropped.take().map(|(_, p)| p),
            _ => None,
        }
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
        assert_eq!(
            seen,
            [
                FileDrag::Enter {
                    count: 2,
                    x: 100.0,
                    y: 50.0
                },
                FileDrag::Over { x: 110.0, y: 55.0 },
                FileDrag::Drop {
                    token: 1,
                    count: 2,
                    x: 110.0,
                    y: 55.0
                },
            ]
        );
        let json = serde_json::to_string(&seen).unwrap();
        assert!(!json.contains("secret") && !json.contains(".pdf"), "{json}");
        assert_eq!(d.take(1), Some(paths));
    }

    #[test]
    fn a_drop_is_taken_once_and_a_new_drag_lets_it_go() {
        let (d, _) = watched();
        let drop = |d: &FileDrops| {
            d.on_event(
                &DragDropEvent::Drop {
                    paths: vec![PathBuf::from("/a.csv")],
                    position: at(0.0, 0.0),
                },
                1.0,
            )
        };
        drop(&d);
        assert_eq!(d.take(2), None, "a token that was never given");
        assert!(d.take(1).is_some());
        assert_eq!(d.take(1), None, "taken twice");

        drop(&d);
        d.on_event(
            &DragDropEvent::Enter {
                paths: vec![],
                position: at(0.0, 0.0),
            },
            1.0,
        );
        assert_eq!(d.take(2), None, "a newer drag replaced the drop");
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

//! A paginated PDF from a webview, written by each engine's own print path (ADR-0024 A.4).
//!
//! This crate is the verification spike (rollout step A2) before it is a feature: [`spike`]
//! holds the fixed test document, and `tests/engines.rs` prints it on the engine of the
//! operating system it runs on and checks the file. The calls into WKWebView and WebView2
//! need `unsafe`; they sit in `macos.rs` and `windows.rs` only, which `crates/xtask-unsafe`
//! pins to their approved text. WebKitGTK's calls are safe Rust (`linux.rs`).

pub mod spike;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as engine;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as engine;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as engine;

pub use engine::print_html_to_pdf;

/// A page, in inches (A4 is 8.27 x 11.69), with margins on every side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    pub margin: f64,
}

impl Page {
    pub const A4: Page = Page {
        width: 8.27,
        height: 11.69,
        margin: 0.79,
    };
    pub const LETTER: Page = Page {
        width: 8.5,
        height: 11.0,
        margin: 0.79,
    };
}

#[derive(Debug, thiserror::Error)]
pub enum PrintError {
    #[error("the engine's print path must run on the main thread")]
    NotMainThread,
    #[error("the page didn't finish loading within {0} seconds")]
    LoadTimeout(u64),
    #[error("the engine didn't finish printing within {0} seconds")]
    PrintTimeout(u64),
    #[error("the engine reported that printing failed: {0}")]
    Engine(String),
    #[error("writing the file: {0}")]
    Io(#[from] std::io::Error),
}

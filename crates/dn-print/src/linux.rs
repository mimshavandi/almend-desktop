//! WebKitGTK's print path on Linux (ADR-0024 A.4): a `WebKitPrintOperation` whose GTK print
//! settings write a PDF file, with no dialog. Safe Rust: the `gtk` and `webkit2gtk` crates
//! hold the FFI.

use crate::{Page, PrintError};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webkit2gtk::{LoadEvent, PrintOperation, PrintOperationExt, WebView, WebViewExt};

const LOAD_SECONDS: u64 = 30;
const PRINT_SECONDS: u64 = 60;

fn pump(until: impl Fn() -> bool, seconds: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !until() {
        if Instant::now() > end {
            return false;
        }
        gtk::main_iteration_do(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Prints `html` to a PDF at `out` on the thread that initialised GTK.
pub fn print_html_to_pdf(html: &str, page: Page, out: &Path) -> Result<(), PrintError> {
    gtk::init().map_err(|e| PrintError::Engine(format!("GTK didn't start (no display?): {e}")))?;
    let window = gtk::OffscreenWindow::new();
    let web = WebView::new();
    window.add(&web);
    window.set_default_size((page.width * 96.0) as i32, (page.height * 96.0) as i32);
    window.show_all();

    let loaded = Rc::new(Cell::new(false));
    {
        let loaded = loaded.clone();
        web.connect_load_changed(move |_, event| {
            if event == LoadEvent::Finished {
                loaded.set(true);
            }
        });
    }
    web.load_html(html, None);
    if !pump(|| loaded.get(), LOAD_SECONDS) {
        return Err(PrintError::LoadTimeout(LOAD_SECONDS));
    }

    let size =
        gtk::PaperSize::new_custom("dn-page", "page", page.width, page.height, gtk::Unit::Inch);
    let setup = gtk::PageSetup::new();
    setup.set_paper_size(&size);
    for set in [
        gtk::PageSetup::set_top_margin,
        gtk::PageSetup::set_bottom_margin,
        gtk::PageSetup::set_left_margin,
        gtk::PageSetup::set_right_margin,
    ] {
        set(&setup, page.margin, gtk::Unit::Inch);
    }
    let settings = gtk::PrintSettings::new();
    settings.set_printer("Print to File");
    settings.set("output-file-format", Some("pdf"));
    settings.set(
        "output-uri",
        Some(&format!("file://{}", out.to_string_lossy())),
    );

    let operation = PrintOperation::new(&web);
    operation.set_page_setup(&setup);
    operation.set_print_settings(&settings);
    let finished = Rc::new(Cell::new(false));
    let failed: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    {
        let finished = finished.clone();
        operation.connect_finished(move |_| finished.set(true));
        let failed = failed.clone();
        operation.connect_failed(move |_, e| *failed.borrow_mut() = Some(e.to_string()));
    }
    operation.print();
    if !pump(
        || finished.get() || failed.borrow().is_some(),
        PRINT_SECONDS,
    ) {
        return Err(PrintError::PrintTimeout(PRINT_SECONDS));
    }
    if let Some(e) = failed.borrow().clone() {
        return Err(PrintError::Engine(e));
    }
    Ok(())
}

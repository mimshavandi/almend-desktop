//! WKWebView's print path on macOS (ADR-0024 A.4): an `NSPrintOperation` that saves to a
//! file, run modally for a hidden window and finished by a callback, so a large document
//! doesn't freeze the app. Not `createPDF`, which makes one tall page and ignores print CSS.
//!
//! The calls need `unsafe` because objc2 marks message sends on framework classes that way;
//! each sits in a function with a plain `#[allow(unsafe_code)]` and a `SAFETY:` comment.
//! `crates/xtask-unsafe` allows `unsafe` in this file only, and only if it is exactly the
//! approved text.

use crate::{Page, PrintError};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSPrintInfo, NSPrintJobSavingURL, NSPrintSaveJob, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{
    NSDate, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSSize, NSString, NSURL,
};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
use std::cell::Cell;
use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use std::time::{Duration, Instant};

const LOAD_SECONDS: u64 = 30;
const PRINT_SECONDS: u64 = 60;
const TITLE_SECONDS: u64 = 5;

struct Outcome {
    done: Cell<bool>,
    ok: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DnPrintDone"]
    #[ivars = Outcome]
    struct Done;

    unsafe impl NSObjectProtocol for Done {}

    impl Done {
        // The selector and signature `runOperationModalForWindow:delegate:didRunSelector:
        // contextInfo:` documents: (id operation, BOOL success, void *contextInfo).
        #[unsafe(method(printOperationDidRun:success:contextInfo:))]
        fn did_run(&self, _operation: &AnyObject, success: bool, _context: *mut c_void) {
            self.ivars().ok.set(success);
            self.ivars().done.set(true);
        }
    }
);

fn pump(until: impl Fn() -> bool, seconds: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !until() {
        if Instant::now() > end {
            return false;
        }
        let slice = NSDate::dateWithTimeIntervalSinceNow(0.02);
        NSRunLoop::currentRunLoop().runUntilDate(&slice);
    }
    true
}

/// Prints `html` to a PDF at `out` on the main thread. `out` should be an app-managed
/// temporary file; the caller moves it to its final place when this returns `Ok`.
#[allow(unsafe_code)]
pub fn print_html_to_pdf(html: &str, page: Page, out: &Path) -> Result<(), PrintError> {
    let mtm = MainThreadMarker::new().ok_or(PrintError::NotMainThread)?;
    let _app = NSApplication::sharedApplication(mtm);
    let points = |inches: f64| inches * 72.0;
    let frame = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(points(page.width), points(page.height)),
    );

    // SAFETY: plain construction of AppKit and WebKit objects on the main thread.
    let (window, web) = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        let config = WKWebViewConfiguration::new(mtm);
        let web = WKWebView::initWithFrame_configuration(mtm.alloc(), frame, &config);
        window.setContentView(Some(&web));
        (window, web)
    };

    let base: Option<Retained<NSURL>> = None;
    // SAFETY: `web` is alive and on the main thread; the string is copied by WebKit.
    let navigation =
        unsafe { web.loadHTMLString_baseURL(&NSString::from_str(html), base.as_deref()) };
    let _ = navigation;
    // SAFETY: reading a property of a live view.
    if !pump(|| unsafe { !web.isLoading() }, LOAD_SECONDS) {
        return Err(PrintError::LoadTimeout(LOAD_SECONDS));
    }

    // The PDF's title is the print job's title. WebKit sets the view's title a moment after
    // the load finishes, and on a loaded machine that moment may be long enough for the job
    // to start untitled, so wait (a few seconds at most; a document may have no title) for it.
    // SAFETY: reading a property of a live view.
    pump(
        || unsafe { web.title() }.is_some_and(|t| t.length() > 0),
        TITLE_SECONDS,
    );
    // SAFETY: reading a property of a live view.
    let title = unsafe { web.title() };

    let url = NSURL::fileURLWithPath(&NSString::from_str(&out.to_string_lossy()));
    // SAFETY: the shared print info is copied before it's changed; the keys and values are
    // the documented ones for saving a job to a file.
    let operation = unsafe {
        let info: Retained<NSPrintInfo> = msg_send![&*NSPrintInfo::sharedPrintInfo(), copy];
        info.setPaperSize(NSSize::new(points(page.width), points(page.height)));
        info.setTopMargin(points(page.margin));
        info.setBottomMargin(points(page.margin));
        info.setLeftMargin(points(page.margin));
        info.setRightMargin(points(page.margin));
        info.setJobDisposition(NSPrintSaveJob);
        info.dictionary()
            .setObject_forKey(&url, ProtocolObject::from_ref(NSPrintJobSavingURL));
        let operation = web.printOperationWithPrintInfo(&info);
        operation.setJobTitle(title.as_deref());
        operation.setShowsPrintPanel(false);
        operation.setShowsProgressPanel(false);
        operation
    };

    let done = Done::alloc(mtm).set_ivars(Outcome {
        done: Cell::new(false),
        ok: Cell::new(false),
    });
    let done: Retained<Done> = unsafe { msg_send![super(done), init] };
    // SAFETY: `done` implements the callback with the signature the call documents, and
    // outlives the operation: this function waits for the callback before returning.
    unsafe {
        operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
            &window,
            Some(&done),
            Some(sel!(printOperationDidRun:success:contextInfo:)),
            ptr::null_mut(),
        );
    }
    if !pump(|| done.ivars().done.get(), PRINT_SECONDS) {
        return Err(PrintError::PrintTimeout(PRINT_SECONDS));
    }
    if !done.ivars().ok.get() {
        return Err(PrintError::Engine(
            "the print operation reported failure".into(),
        ));
    }
    Ok(())
}

//! WebView2's print path on Windows (ADR-0024 A.4): `PrintToPdf` with an explicit page size
//! (the default is Letter), explicit margins, backgrounds on and the built-in header and
//! footer off (the header would print the document's address).
//!
//! The COM calls need `unsafe`. `crates/xtask-unsafe` allows `unsafe` in this file only, and
//! only if it is exactly the approved text.

use crate::{Page, PrintError};
use std::path::Path;
use std::sync::mpsc;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE, CreateCoreWebView2EnvironmentWithOptions,
    ICoreWebView2_7, ICoreWebView2Controller, ICoreWebView2Environment, ICoreWebView2Environment6,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    NavigationCompletedEventHandler, PrintToPdfCompletedHandler, wait_with_pump,
};
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{Interface, PCWSTR, w};

fn engine(e: impl std::fmt::Display) -> PrintError {
    PrintError::Engine(e.to_string())
}

/// Prints `html` to a PDF at `out`, on a thread that can run COM in an apartment and pump
/// messages (the test's main thread, or the app's).
#[allow(unsafe_code)]
pub fn print_html_to_pdf(html: &str, page: Page, out: &Path) -> Result<(), PrintError> {
    // SAFETY: plain COM initialisation of the calling thread; a thread already initialised
    // differently reports an error, which is returned.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(engine)?;

    // SAFETY: a hidden popup window of the built-in STATIC class that hosts the webview. It
    // is destroyed before this function returns.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            (page.width * 96.0) as i32,
            (page.height * 96.0) as i32,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(engine)?;
    let result = run(hwnd, html, page, out);
    // SAFETY: `hwnd` is the window created above, destroyed once, on its own thread.
    let _ = unsafe { DestroyWindow(hwnd) };
    result
}

#[allow(unsafe_code)]
fn run(hwnd: HWND, html: &str, page: Page, out: &Path) -> Result<(), PrintError> {
    let (tx, rx) = mpsc::channel();
    // SAFETY: the callback owns what it needs; `wait_with_pump` keeps messages flowing until
    // it fires, which COM requires for the completion to be delivered.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |code, env| {
                let r =
                    code.and_then(|()| env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                tx.send(r)
                    .map_err(|_| windows::core::Error::from(E_POINTER))
            })),
        )
    }
    .map_err(engine)?;
    let env: ICoreWebView2Environment = wait_with_pump(rx).map_err(engine)?.map_err(engine)?;

    let (tx, rx) = mpsc::channel();
    // SAFETY: as above; `hwnd` outlives the controller, which `run`'s caller drops first.
    unsafe {
        env.CreateCoreWebView2Controller(
            hwnd,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |code, c| {
                let r = code.and_then(|()| c.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                tx.send(r)
                    .map_err(|_| windows::core::Error::from(E_POINTER))
            })),
        )
    }
    .map_err(engine)?;
    let controller: ICoreWebView2Controller =
        wait_with_pump(rx).map_err(engine)?.map_err(engine)?;
    // SAFETY: plain property calls on live COM objects of this thread.
    let web = unsafe {
        controller
            .SetBounds(RECT {
                left: 0,
                top: 0,
                right: (page.width * 96.0) as i32,
                bottom: (page.height * 96.0) as i32,
            })
            .map_err(engine)?;
        controller.CoreWebView2().map_err(engine)?
    };

    let (tx, rx) = mpsc::channel();
    let mut token = Default::default();
    // SAFETY: the handler only sends on a channel; the registration is removed below.
    unsafe {
        web.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                let _ = tx.send(());
                Ok(())
            })),
            &mut token,
        )
        .map_err(engine)?;
        let html16: Vec<u16> = html.encode_utf16().chain(Some(0)).collect();
        web.NavigateToString(PCWSTR(html16.as_ptr()))
            .map_err(engine)?;
    }
    wait_with_pump(rx).map_err(engine)?;
    // SAFETY: `token` came from the registration above.
    unsafe { web.remove_NavigationCompleted(token) }.map_err(engine)?;

    // SAFETY: settings are a fresh object from the environment; the output path is a
    // NUL-terminated UTF-16 buffer that lives until the call returns.
    let (tx, rx) = mpsc::channel();
    unsafe {
        let env6: ICoreWebView2Environment6 = env.cast().map_err(engine)?;
        let settings = env6.CreatePrintSettings().map_err(engine)?;
        // Measured in the spike: a wide page printed portrait whatever the width and height
        // said, and landscape alone changed nothing. WebView2 takes the size as a portrait page
        // and rotates it for landscape, so a wide page is given as tall and rotated.
        let landscape = page.width > page.height;
        let (w, h) = if landscape {
            (page.height, page.width)
        } else {
            (page.width, page.height)
        };
        // PROBE (temporary): DN_PRINT_PROBE="w,h,L|P" overrides the above.
        let (w, h, landscape) = match std::env::var("DN_PRINT_PROBE") {
            Ok(v) => {
                let p: Vec<&str> = v.split(',').collect();
                (p[0].parse().unwrap(), p[1].parse().unwrap(), p[2] == "L")
            }
            Err(_) => (w, h, landscape),
        };
        settings.SetPageWidth(w).map_err(engine)?;
        settings.SetPageHeight(h).map_err(engine)?;
        if landscape {
            settings
                .SetOrientation(COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE)
                .map_err(engine)?;
        }
        settings.SetMarginTop(page.margin).map_err(engine)?;
        settings.SetMarginBottom(page.margin).map_err(engine)?;
        settings.SetMarginLeft(page.margin).map_err(engine)?;
        settings.SetMarginRight(page.margin).map_err(engine)?;
        settings.SetShouldPrintBackgrounds(true).map_err(engine)?;
        settings
            .SetShouldPrintHeaderAndFooter(false)
            .map_err(engine)?;
        let path16: Vec<u16> = out
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let web7: ICoreWebView2_7 = web.cast().map_err(engine)?;
        web7.PrintToPdf(
            PCWSTR(path16.as_ptr()),
            &settings,
            &PrintToPdfCompletedHandler::create(Box::new(move |code, ok| {
                let _ = tx.send(code.map(|()| ok));
                Ok(())
            })),
        )
        .map_err(engine)?;
    }
    match wait_with_pump(rx).map_err(engine)?.map_err(engine)? {
        true => Ok(()),
        false => Err(PrintError::Engine("PrintToPdf reported failure".into())),
    }
}

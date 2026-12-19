//! TEMPORARY: what WebView2 does with page size and orientation (Windows only).
#[cfg(target_os = "windows")]
fn main() {
    use dn_print::{Page, spike};
    use lopdf::{Document, Object};
    let page = Page {
        width: 13.333,
        height: 7.5,
        margin: 0.5,
    };
    for v in [
        "13.333,7.5,P",
        "13.333,7.5,L",
        "7.5,13.333,P",
        "7.5,13.333,L",
        "13.333,7.5,P",
        "8.5,11,P",
        "8.5,11,L",
        "11,8.5,P",
        "11,8.5,L",
    ] {
        unsafe_env(v);
        let out = std::env::temp_dir().join("dn-print-probe.pdf");
        let _ = std::fs::remove_file(&out);
        let r = dn_print::print_html_to_pdf(&spike::html(), page, &out);
        let doc = Document::load(&out).ok();
        let info = doc.and_then(|d| {
            let (_, id) = d.get_pages().into_iter().next()?;
            let pd = d.get_dictionary(id).ok()?;
            let mb = pd
                .get(b"MediaBox")
                .ok()
                .and_then(|o| o.as_array().ok())
                .map(|a| {
                    a.iter()
                        .map(|x| x.as_float().unwrap_or(0.0))
                        .collect::<Vec<f32>>()
                });
            let rot = pd.get(b"Rotate").ok().map(|o| format!("{o:?}"));
            let _: Option<&Object> = None;
            Some((mb, rot, d.get_pages().len()))
        });
        println!("probe {v}: {r:?} -> {info:?}");
    }
}
#[cfg(target_os = "windows")]
fn unsafe_env(v: &str) {
    // The harness sets the variable through the process environment block via the CRT.
    // SAFETY-free route: spawn nothing, use std::env::set_var, which is safe on this edition?
    std::env::set_var("DN_PRINT_PROBE", v);
}
#[cfg(not(target_os = "windows"))]
fn main() {}

//! Google's Search Suggestions for a grounded Gemini answer (#707, ADR-0020 §7).
//!
//! Google's terms require showing an answer grounded with Google Search together with its
//! Search Suggestions (`searchEntryPoint.renderedContent`, Google's HTML and CSS), unchanged.
//! That markup is third-party, so it never enters the app's own page:
//!
//! - The artifact origin serves it at `/suggestions/<message id>` as a document of its own:
//!   Google's bytes as stored, then one script of ours ([`CLICK_SCRIPT`]) after them.
//! - The document's CSP allows no network at all (no `connect`, `font`, `frame` or remote
//!   images), and only our script, by its hash: nothing in Google's markup can run, fetch or
//!   track. `sandbox allow-scripts` gives it an opaque origin, without popups, top
//!   navigation or same-origin access, whatever the iframe says.
//! - Our script sends the parent two things: an `https` link that was clicked (the app opens
//!   it through the link confirmation) and the document's height. Anything else is ignored.

use crate::state::AppState;
use dn_core::Id;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use tauri::http::{Request, Response, StatusCode, header};

/// Where the frame is served on the artifact origin.
pub const PATH_PREFIX: &str = "/suggestions/";

/// Whether `path` is a suggestions document (`/suggestions/<id>`).
pub fn is_path(path: &str) -> bool {
    path.strip_prefix(PATH_PREFIX)
        .is_some_and(|id| parse_id(id).is_some())
}

/// A canonical message id (lowercase hyphenated UUID) and nothing else.
pub(crate) fn parse_id(s: &str) -> Option<Id> {
    let id: Id = serde_json::from_value(serde_json::Value::String(s.into())).ok()?;
    (id.to_string() == s).then_some(id)
}

/// Ours, after Google's markup: link clicks (https only) and the height go to the parent.
pub const CLICK_SCRIPT: &str = r#"(function(){function link(e){var a=e.target&&e.target.closest&&e.target.closest("a[href]");if(!a)return;e.preventDefault();var u;try{u=new URL(a.href)}catch(_){return}if(u.protocol==="https:")parent.postMessage({almendSuggestionLink:u.href},"*")}document.addEventListener("click",link,true);document.addEventListener("auxclick",link,true);function h(){parent.postMessage({almendSuggestionHeight:document.documentElement.scrollHeight},"*")}addEventListener("load",h);new ResizeObserver(h).observe(document.documentElement)})();"#;

/// The document's CSP (agreed with the lead for #707).
pub fn csp() -> &'static str {
    static CSP: OnceLock<String> = OnceLock::new();
    CSP.get_or_init(|| {
        let hash = base64(&Sha256::digest(CLICK_SCRIPT.as_bytes()));
        format!(
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:; \
             script-src 'sha256-{hash}'; form-action 'none'; base-uri 'none'; \
             sandbox allow-scripts; {}",
            crate::artifacts::frame_ancestors(false)
        )
    })
}

/// The document for `path`: Google's markup for that message, or 404.
pub fn response(state: &AppState, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let id = req
        .uri()
        .path()
        .strip_prefix(PATH_PREFIX)
        .and_then(parse_id);
    let html = (req.method() == tauri::http::Method::GET)
        .then_some(id)
        .flatten()
        .and_then(|id| stored(state, id));
    match html {
        Some(html) => page(&html),
        None => not_found(),
    }
}

fn stored(state: &AppState, id: Id) -> Option<String> {
    let db = state.db().ok()?;
    match dn_store::chat::search_suggestions(&db, id) {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!("couldn't read search suggestions: {e}");
            None
        }
    }
}

/// Our script in `<head>`, then Google's markup unchanged: markup that is left open (a
/// `<script>`, `<!--`, `<textarea>`, `<plaintext>`) can't swallow our script, which is
/// already listening on `document`.
pub fn page(google_html: &str) -> Response<Vec<u8>> {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><script>{CLICK_SCRIPT}</script></head><body>{google_html}</body></html>"
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CONTENT_SECURITY_POLICY, csp())
        .header("X-Content-Type-Options", "nosniff")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header("X-DNS-Prefetch-Control", "off")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body.into_bytes())
        .expect("static response")
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "text/plain")
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
        .body(b"not found".to_vec())
        .expect("static response")
}

/// Standard base64 with padding (for the CSP hash).
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= c.len() {
                T[(n >> shift & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_frame_csp_allows_no_network_and_only_our_script() {
        let hash = base64(&Sha256::digest(CLICK_SCRIPT.as_bytes()));
        assert_eq!(
            csp(),
            format!(
                "default-src 'none'; style-src 'unsafe-inline'; img-src data:; \
                 script-src 'sha256-{hash}'; form-action 'none'; base-uri 'none'; \
                 sandbox allow-scripts; {}",
                crate::artifacts::frame_ancestors(false)
            )
        );
        for absent in [
            "connect-src",
            "font-src",
            "frame-src",
            "allow-popups",
            "allow-same-origin",
            "allow-top-navigation",
            "unsafe-eval",
            " https: ",
            " http: ",
            " data: *",
        ] {
            assert!(!csp().contains(absent), "{absent}");
        }
        let r = page(
            "<style>.c{color:red}</style><a class=c href=\"https://www.google.com/search?q=x\">x</a>",
        );
        assert_eq!(r.headers()[header::CONTENT_SECURITY_POLICY], csp());
    }

    /// Our script comes first, in `<head>`; Google's markup follows unchanged, so markup
    /// left open can't swallow it.
    #[test]
    fn our_script_comes_before_google_markup_even_left_open() {
        for google in [
            "<style>.chip{}</style><div class=\"chip\">rust release</div>",
            "<a href=\"https://www.google.com/\">x</a><script>",
            "<a href=\"https://www.google.com/\">x</a><plaintext>",
            "<!--<textarea>",
        ] {
            let r = page(google);
            assert_eq!(r.headers()["X-DNS-Prefetch-Control"], "off");
            let body = String::from_utf8(r.body().clone()).unwrap();
            let ours = body
                .find(&format!(
                    "<head><meta charset=\"utf-8\"><script>{CLICK_SCRIPT}</script></head>"
                ))
                .expect("our script in head");
            let at = body.find(google).expect("unchanged");
            assert!(ours < at, "{google}");
            assert!(body[at..].starts_with(google));
        }
    }

    #[test]
    fn a_message_without_suggestions_or_a_bad_path_is_404() {
        assert!(!is_path("/suggestions/"));
        assert!(!is_path("/suggestions/../frame/"));
        assert!(!is_path("/frame/"));
        assert!(is_path(&format!("/suggestions/{}", Id::new())));
    }
}

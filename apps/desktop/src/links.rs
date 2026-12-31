//! Links open in the system browser (T-SHELL-09, issue #50; #2033).
//!
//! The webview can only *ask*: `open_link` checks the URL here (http/https only, no
//! credentials, a host, a sane length), then shows a native confirmation from Rust with the
//! site the link goes to, and only on "Open" hands it to the system browser. Answers are
//! untrusted, so the user always sees where a link goes, outside the page that showed it. The
//! dialog shows the scheme and host only: a path or query can carry a sign-in token, and
//! nothing on screen should show it.
//!
//! The app's own buttons use `open_trusted_link`: an address on [`TRUSTED_HOSTS`] (exact
//! `https` and host, no port) opens at once; any other asks as `open_link` does. The list is
//! fixed here; content and settings can't add to it. The webview has no opener permission of
//! its own.

use url::Url;

/// Longest link we offer to open (longer ones are almost always tracking or data blobs).
pub const MAX_LINK_LEN: usize = 2048;

/// Why a link can't be opened, in the user's words.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

/// Checks a link from an answer. Returns the normalised URL the confirmation shows (hosts
/// in punycode, so look-alike characters are visible).
pub fn check_link(raw: &str) -> Result<Url, Refused> {
    let raw = raw.trim();
    if raw.len() > MAX_LINK_LEN {
        return Err(Refused("This link is too long to open safely."));
    }
    // The URL parser silently drops tabs and newlines; direction marks can reorder what the
    // dialog shows. A link with either isn't what it looks like.
    if raw.chars().any(|c| c.is_control() || is_bidi_control(c)) {
        return Err(Refused(
            "This link has hidden characters in it, so Almend won't open it.",
        ));
    }
    let u = Url::parse(raw).map_err(|_| Refused("This isn't a web address Almend can open."))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(Refused(
            "Only web links (http and https) open from answers.",
        ));
    }
    if u.host_str().is_none_or(str::is_empty) {
        return Err(Refused("This isn't a web address Almend can open."));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(Refused(
            "This link has a user name or password in it, so Almend won't open it.",
        ));
    }
    Ok(u)
}

/// The hosts the app's own buttons open without asking: almend.ai, and the payment
/// provider's customer portal (live and test). Matched exactly, never by suffix.
pub const TRUSTED_HOSTS: &[&str] = &[
    "almend.ai",
    "customer-portal.paddle.com",
    "sandbox-customer-portal.paddle.com",
];

/// Whether a checked link may open without asking: `https`, a host on [`TRUSTED_HOSTS`]
/// exactly, and no port other than the default.
pub fn is_trusted(u: &Url) -> bool {
    u.scheme() == "https"
        && u.port().is_none()
        && matches!(u.host(), Some(url::Host::Domain(d)) if TRUSTED_HOSTS.contains(&d))
}

/// Who asks to open a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// One of the app's own buttons (`open_trusted_link`).
    AppButton,
    /// A link in an answer, a source or other outside content (`open_link`).
    Content,
}

/// Whether a checked link opens without the confirmation: only from the app's own buttons,
/// and only to a trusted address. A link in an answer always asks, wherever it goes.
pub fn opens_without_asking(caller: Caller, u: &Url) -> bool {
    caller == Caller::AppButton && is_trusted(u)
}

/// Characters that change the display order of text (RTL/LTR overrides, isolates, marks).
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn is_loopback(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

/// The confirmation's text: the site (scheme and host, and a port if any) on its own line,
/// never the path, query or fragment, with notes for plain http, encoded host names and
/// links to this computer.
pub fn confirm_text(u: &Url) -> String {
    let site = match u.port() {
        Some(p) => format!("{}://{}:{p}", u.scheme(), u.host_str().unwrap_or("")),
        None => format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")),
    };
    let mut t = format!("Open this link in your browser?\n\nSite: {site}");
    if is_loopback(u) {
        t.push_str("\n\nThis link points to your own computer.");
    }
    if u.scheme() == "http" {
        t.push_str("\n\nThis address isn't encrypted (http).");
    }
    if u.host_str()
        .is_some_and(|h| h.split('.').any(|l| l.starts_with("xn--")))
    {
        t.push_str(
            "\n\nThe address uses non-Latin characters; it's shown in its encoded form so look-alike letters can't hide where it goes.",
        );
    }
    t.push_str("\n\nOpen it only if you trust this site.");
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_links_pass() {
        for ok in [
            "https://example.com",
            "https://example.com/a?b=c#d",
            "http://localhost:8080/x",
            "  https://example.com/trimmed  ",
        ] {
            assert!(check_link(ok).is_ok(), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox",
            "mailto:a@example.com",
            "almend://models/add?repo=x/y",
            "ms-settings:privacy",
            "smb://server/share",
            "/relative/path",
            "#anchor",
            "https://",
            "https://user:pw@example.com/",
            "https://user@example.com/",
            "",
        ] {
            assert!(check_link(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_LINK_LEN));
        assert!(check_link(&long).is_err());
    }

    #[test]
    fn hostile_forms_are_refused() {
        let at_limit = format!("https://example.com/{}", "a".repeat(MAX_LINK_LEN - 20));
        assert_eq!(at_limit.len(), MAX_LINK_LEN);
        assert!(check_link(&at_limit).is_ok(), "exactly the limit is fine");
        assert!(
            check_link(&format!("{at_limit}a")).is_err(),
            "one over is refused"
        );
        for bad in [
            "intent://scan/#Intent;scheme=zxing;end",
            "http://[fe80::1%25eth0]/",
            "https://:pw@example.com/",
            "https://example.com/\nhttps://evil.com",
            "https://exa\tmple.com/",
            "https://example.com/\u{202E}moc.elppa",
            "https://\u{2066}example.com\u{2069}/",
        ] {
            assert!(check_link(bad).is_err(), "{bad:?}");
        }
        // A %-encoded host is decoded, so the dialog shows the real one.
        let u = check_link("https://%65vil.com/").unwrap();
        assert_eq!(u.host_str(), Some("evil.com"));
        assert!(confirm_text(&u).contains("Site: https://evil.com"));
    }

    #[test]
    fn the_dialog_shows_the_site_and_never_the_path_query_or_fragment() {
        let tricky = format!("https://evil.com/https://apple.com/{}", "x".repeat(400));
        let t = confirm_text(&check_link(&tricky).unwrap());
        assert!(t.lines().any(|l| l == "Site: https://evil.com"), "{t}");
        assert!(!t.contains("apple.com"), "{t}");
        let portal =
            "https://customer-portal.paddle.com/cpl_01?token=pga_secret&action=overview#plan";
        let t = confirm_text(&check_link(portal).unwrap());
        assert!(
            t.lines()
                .any(|l| l == "Site: https://customer-portal.paddle.com"),
            "{t}"
        );
        for hidden in [
            "?token",
            "token=",
            "pga_secret",
            "cpl_01",
            "#plan",
            "overview",
        ] {
            assert!(!t.contains(hidden), "{hidden} in {t}");
        }
        assert!(t.ends_with("Open it only if you trust this site."), "{t}");
        assert!(!t.contains("AI"), "{t}");
        assert!(
            confirm_text(&check_link("https://example.com:8443/x").unwrap())
                .contains("Site: https://example.com:8443")
        );
    }

    #[test]
    fn a_link_in_an_answer_always_asks_and_an_app_button_asks_off_the_list() {
        let portal = check_link("https://customer-portal.paddle.com/cpl_01?token=x").unwrap();
        assert!(opens_without_asking(Caller::AppButton, &portal));
        assert!(!opens_without_asking(Caller::Content, &portal));
        let site = check_link("https://almend.ai/").unwrap();
        assert!(!opens_without_asking(Caller::Content, &site));
        let other = check_link("https://customer-portal.paddle.com.evil.test/").unwrap();
        assert!(!opens_without_asking(Caller::AppButton, &other));
    }

    #[test]
    fn only_exact_https_hosts_on_the_list_are_trusted() {
        for ok in [
            "https://almend.ai",
            "https://almend.ai/buy?claim=0123",
            "https://ALMEND.ai/",
            "https://almend.ai:443/",
            "https://customer-portal.paddle.com/cpl_01?token=x",
            "https://sandbox-customer-portal.paddle.com/cpl_01",
        ] {
            assert!(is_trusted(&check_link(ok).unwrap()), "{ok}");
        }
        for look_alike in [
            "https://customer-portal.paddle.com.evil.test/",
            "https://evil-customer-portal.paddle.com/",
            "https://paddle.com/",
            "https://www.almend.ai/",
            "https://evilalmend.ai/",
            "https://almend.ai.evil.test/",
            "https://almend.ai./",
            "https://xn--lmend-6qa.ai/",
            "http://almend.ai/",
            "https://almend.ai:8443/",
            "https://evil.test/https://almend.ai/",
            "https://evil.test/?u=https://customer-portal.paddle.com",
        ] {
            assert!(
                !is_trusted(&check_link(look_alike).unwrap()),
                "{look_alike}"
            );
        }
    }

    #[test]
    fn links_to_this_computer_say_so() {
        for local in [
            "http://localhost:3000/",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://app.localhost/",
        ] {
            let t = confirm_text(&check_link(local).unwrap());
            assert!(t.contains("points to your own computer"), "{local}");
        }
        assert!(
            !confirm_text(&check_link("https://example.com/").unwrap()).contains("own computer")
        );
    }

    #[test]
    fn the_confirmation_shows_the_real_destination() {
        // A look-alike host is shown in punycode, not as the friendly text.
        let u = check_link("https://аpple.com/login").unwrap(); // Cyrillic "а"
        let t = confirm_text(&u);
        assert!(t.contains("Site: https://xn--pple-43d.com"), "{t}");
        assert!(!t.contains("/login"), "{t}");
        assert!(t.contains("encoded form"));
        // Backslashes and odd spacing can't disguise the host.
        let u = check_link("https://example.com\\@evil.com/").unwrap();
        assert_eq!(u.host_str(), Some("example.com"));
        let t = confirm_text(&check_link("http://example.com/").unwrap());
        assert!(t.contains("isn't encrypted"));
    }
}

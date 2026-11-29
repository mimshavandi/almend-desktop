//! Outlook mail and calendar through Microsoft Graph, for personal Microsoft accounts with
//! the person's own Entra app (#475). Read only: every request is a GET, and the tokens ask
//! for `Mail.Read`, `Calendars.Read` and `offline_access`, nothing more.
//!
//! - [`graph::GraphClient`]: GET requests to Graph's fixed address, with the token from
//!   [`dn_tools::OAuthManager::access_token_fixed`].
//! - [`tools::tools`]: the in-process tools, registered with
//!   [`dn_tools::Executor::add_plugin`] under [`PLUGIN_ID`], so they take the same path as
//!   every tool: preflight, risk level, the person's choices, approval, ledger, narrowing.
//! - [`slots`]: free time worked out locally from the calendar.
//!
//! Sending and answering are a later, separate decision. They would add a scope set, a
//! POST in the client and tools marked approval-required in the same table; nothing here
//! sends.

pub mod graph;
pub mod slots;
pub mod tools;

use dn_tools::oauth::{FixedAuthServer, microsoft};

/// The executor's add-on id for these tools: `plugin:outlook`, tools `plugin.outlook.<name>`.
pub const PLUGIN_ID: &str = "outlook";

/// The scopes the read tools need, and all that is asked for.
pub const READ_SCOPES: [&str; 3] = [
    "https://graph.microsoft.com/Mail.Read",
    "https://graph.microsoft.com/Calendars.Read",
    microsoft::OFFLINE_ACCESS,
];

/// Sign-in for the person's own Entra app on Microsoft's personal-account endpoints, with
/// the read scopes. `credential_secret_id` names the keychain entry for the tokens.
pub fn auth_server(
    client_id: impl Into<String>,
    credential_secret_id: impl Into<String>,
) -> FixedAuthServer {
    microsoft::consumers(
        PLUGIN_ID,
        client_id,
        READ_SCOPES.iter().map(|s| s.to_string()).collect(),
        credential_secret_id,
    )
}

/// Text from Graph as it may go into logs and error messages: no control, separator or
/// bidi characters, at most 300 characters.
pub(crate) fn clean(text: &str) -> String {
    const MAX: usize = 300;
    let mut out: String = text
        .chars()
        .map(|c| {
            let hidden = c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}')
                || ('\u{202a}'..='\u{202e}').contains(&c)
                || ('\u{2066}'..='\u{2069}').contains(&c);
            if hidden { ' ' } else { c }
        })
        .take(MAX)
        .collect();
    if text.chars().count() > MAX {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_asks_for_the_read_scopes_only() {
        let s = auth_server("00000000-0000-0000-0000-000000000000", "outlook.me.oauth");
        s.validate().unwrap();
        assert_eq!(s.scopes, READ_SCOPES.map(String::from).to_vec());
        assert_eq!(s.resource, microsoft::GRAPH_RESOURCE);
        assert!(
            s.scopes
                .iter()
                .all(|x| !x.contains("Send") && !x.contains("ReadWrite"))
        );
    }

    #[test]
    fn clean_strips_control_characters_and_caps() {
        assert_eq!(clean("a\r\nb\u{202e}c"), "a  b c");
        assert_eq!(clean(&"x".repeat(400)).chars().count(), 301);
    }
}

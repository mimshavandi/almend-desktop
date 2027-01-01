// SPDX-License-Identifier: Elastic-2.0
//! The link that opens an installed app: `almend://app/<id>`, and nothing else.
//!
//! A link is untrusted data. It goes through [`AppLink::parse`] and never into command-line
//! handling. The parser accepts exactly the scheme, the host `app` and one lowercase
//! hyphenated UUID; a query, a fragment, a port, user information, a trailing slash or any
//! other character is refused. The id alone names the app: no path, file or content travels
//! in a link.

use dn_core::Id;
use thiserror::Error;

const PREFIX: &str = "almend://app/";
/// `almend://app/` plus a 36-character UUID.
const LEN: usize = PREFIX.len() + 36;

#[derive(Debug, PartialEq, Eq, Error)]
pub enum LinkError {
    #[error("this isn't a link to an app")]
    NotAnAppLink,
    #[error("the link's app id is not valid")]
    BadId,
}

/// A parsed `almend://app/<id>` link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLink {
    pub id: Id,
}

impl AppLink {
    pub fn parse(url: &str) -> Result<Self, LinkError> {
        if url.len() != LEN || !url.is_ascii() {
            return Err(if url.starts_with(PREFIX) {
                LinkError::BadId
            } else {
                LinkError::NotAnAppLink
            });
        }
        let Some(id) = url.strip_prefix(PREFIX) else {
            return Err(LinkError::NotAnAppLink);
        };
        // Only a lowercase, hyphenated UUID: the form `Id` prints, so a link round-trips.
        if !id
            .bytes()
            .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(LinkError::BadId);
        }
        let uuid = id.parse().map_err(|_| LinkError::BadId)?;
        let id = Id(uuid);
        // The nil id is no app's id.
        if uuid.is_nil() {
            return Err(LinkError::BadId);
        }
        if id.to_string() != id_str(url) {
            return Err(LinkError::BadId);
        }
        Ok(Self { id })
    }

    /// The link for an app.
    pub fn url(id: Id) -> String {
        format!("{PREFIX}{id}")
    }
}

fn id_str(url: &str) -> &str {
    &url[PREFIX.len()..]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn a_link_round_trips() {
        let id = Id::new();
        assert_eq!(AppLink::parse(&AppLink::url(id)).unwrap().id, id);
    }

    #[test]
    fn hostile_links_are_refused() {
        for url in [
            "",
            "almend://app/",
            "almend://app",
            "almend://models/add?repo=a/b",
            "ALMEND://app/00000000-0000-4000-8000-000000000001",
            "almend://App/00000000-0000-4000-8000-000000000001",
            "almend://app/00000000-0000-4000-8000-000000000001/",
            "almend://app/00000000-0000-4000-8000-000000000001?x=1",
            "almend://app/00000000-0000-4000-8000-000000000001#x",
            "almend://app/00000000-0000-4000-8000-000000000001 ",
            "almend://app/00000000-0000-4000-8000-00000000000G",
            "almend://app/00000000-0000-4000-8000-00000000000A",
            "almend://app/{00000000-0000-4000-8000-000000000001}",
            "almend://app/00000000000040008000000000000001",
            "almend://app/urn:uuid:00000000-0000-4000-8000-0000000000",
            "almend://user@app/00000000-0000-4000-8000-000000000001",
            "almend://app:1/00000000-0000-4000-8000-000000000001",
            "almend://app/../../etc/passwd",
            "almend://app/00000000-0000-4000-8000-00000000000é",
            "https://app/00000000-0000-4000-8000-000000000001",
            "almend://app/00000000-0000-4000-8000-%30%30%30%30%30%30%30%30%30%30%30%31",
            "almend://app/%30%30%30%30%30%30%30%30-0000-4000-8000-000000000001",
            "almend://app/00000000-0000-4000-8000-000000000001%0d%0a",
            "almend://app/00000000-0000-4000-8000-00000000000\0",
            "almend://app/00000000-0000-4000-8000-000000000001\r\n",
            "almend://app/\n00000000-0000-4000-8000-000000000001",
            " almend://app/00000000-0000-4000-8000-000000000001",
            "\talmend://app/00000000-0000-4000-8000-000000000001",
            "almend://app/00000000-0000-4000-8000-0000000000012",
            "almend://app/00000000-0000-4000-8000-00000000001",
            "almend:///app/00000000-0000-4000-8000-000000000001",
            "almend:/app/00000000-0000-4000-8000-000000000001",
            "almend://app//00000000-0000-4000-8000-000000000001",
            "almend://app/00000000-0000-0000-0000-000000000000",
        ] {
            assert!(AppLink::parse(url).is_err(), "{url}");
        }
    }

    #[test]
    fn the_good_form_parses() {
        let l = AppLink::parse(&format!("{PREFIX}{ID}")).unwrap();
        assert_eq!(l.id.to_string(), ID);
    }

    #[test]
    fn a_non_ascii_link_never_panics() {
        for url in ["almend://app/é", "é", "almend://app/\u{202e}"] {
            let _ = AppLink::parse(url);
        }
    }
}

//! A cloud model's own web search (#369, ADR-0020 §6–7), handled the same way for every
//! provider: an adapter that supports it adds its own request field and maps its own
//! citations to [`WebCitation`]; everything else is here. A provider or model that can't
//! search refuses the request ([`unsupported`]): it never answers without searching when
//! the person asked for search.

use crate::util::Emit;
use crate::{emit, http::unavailable};
use dn_core::CoreError;
use dn_core::chat::{StreamEvent, WebCitation};
use serde_json::Value;

/// The longest title or cited passage kept from a provider's citation. They come from web
/// pages: untrusted, shown as text and quoted as untrusted when given to a model again.
const MAX_FIELD: usize = 2_000;
/// The longest address kept; a longer one is dropped.
const MAX_URL: usize = 2_048;
/// The most pages kept from one answer; later ones are dropped.
pub(crate) const MAX_CITATIONS: usize = 50;

/// The request asked for the provider's own search, and this provider can't do it here.
pub(crate) fn unsupported(provider_id: &str) -> CoreError {
    unavailable(
        format!(
            "{provider_id} can't search the web from Almend yet. Turn off its own search for \
             this model in Settings, or choose a model whose search is supported."
        ),
        format!("{provider_id}: native web search not supported"),
        vec![],
    )
}

/// One of a page's text fields, trimmed and capped; `None` when empty or missing.
pub(crate) fn field(v: &Value, key: &str) -> Option<String> {
    let s = v.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.chars().take(MAX_FIELD).collect())
}

/// The pages a call cited, each once, in the order first cited. Sent as one
/// [`StreamEvent::WebCitations`] before the call's `Done`.
#[derive(Default)]
pub(crate) struct Citations(Vec<WebCitation>);

impl Citations {
    /// Adds a citation of `url` (an `http(s)` address of at most 2,048 characters; anything
    /// else isn't kept), up to [`MAX_CITATIONS`] pages.
    pub(crate) fn add(&mut self, url: &str, title: Option<String>, cited_text: Option<String>) {
        let url = url.trim();
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web
            || url.len() > MAX_URL
            || self.0.len() >= MAX_CITATIONS
            || self.0.iter().any(|c| c.url == url)
        {
            return;
        }
        self.0.push(WebCitation {
            url: url.to_owned(),
            title,
            cited_text,
        });
    }

    /// Sends the citations, if any.
    pub(crate) async fn send(self, tx: &Emit) -> Result<(), CoreError> {
        if self.0.is_empty() {
            return Ok(());
        }
        emit(tx, StreamEvent::WebCitations { citations: self.0 }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_are_kept_once_each_within_the_caps() {
        let mut c = Citations::default();
        c.add("https://a.example/", None, None);
        c.add("https://a.example/", None, None);
        c.add("javascript:alert(1)", None, None);
        c.add(
            &format!("https://b.example/{}", "x".repeat(MAX_URL)),
            None,
            None,
        );
        assert_eq!(c.0.len(), 1);
        for i in 0..100 {
            c.add(&format!("https://p{i}.example/"), None, None);
        }
        assert_eq!(c.0.len(), MAX_CITATIONS);
    }
}

//! Pictures in a request (#2053): the bytes of a message's [`ContentPart::Image`] parts,
//! read through the app's [`ImageSource`] and sent in each provider's own format.
//!
//! A picture is never dropped or replaced by a note: a request with one fails clearly, before
//! anything is sent, when the adapter has no source, when the provider can't take pictures
//! here (Kimi), when a picture is in a message other than the person's, when it isn't a JPEG,
//! PNG, GIF or WebP, or when it or the request's pictures together are too large.

use crate::adapter::Inner;
use crate::http::unavailable;
use dn_core::CoreError;
use dn_core::chat::{ChatRequest, ContentPart, Role};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Debug;

/// Most bytes of one picture: its Base64 is then at most 5 MB, Anthropic's limit per picture
/// and the strictest of the providers here.
pub const MAX_PICTURE_BYTES: u64 = 3_750_000;
/// Most bytes of all the pictures one request carries: their Base64 stays under Gemini's
/// 20 MB limit for a whole request, with room for the text.
pub const MAX_REQUEST_PICTURE_BYTES: u64 = 14_000_000;

/// The picture types every provider here reads, by their magic bytes.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

const SUPPORTED: [&str; 4] = ["image/jpeg", "image/png", "image/gif", "image/webp"];

/// One picture as the app hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Its display name, for messages about it.
    pub name: String,
    /// Its type, from its bytes ([`picture_type`]); never taken from the message.
    pub mime_type: String,
    pub base64: String,
}

/// Where an adapter reads a picture, by the part's `attachment_id`. The app keeps the copies
/// and answers with one (type from its bytes, at most [`MAX_PICTURE_BYTES`]), or with a typed
/// error.
pub trait ImageSource: Send + Sync + Debug {
    /// Blocking (reads a file): called on the blocking pool.
    fn read(&self, attachment_id: &str) -> Result<Picture, CoreError>;
}

/// A request's pictures by attachment id. Empty when it has none.
#[derive(Debug, Default)]
pub(crate) struct Pictures(HashMap<String, Picture>);

impl Pictures {
    fn get(&self, attachment_id: &str) -> Result<&Picture, CoreError> {
        self.0.get(attachment_id).ok_or_else(|| {
            unavailable(
                "A picture in this chat couldn't be read.",
                format!("picture {attachment_id} wasn't loaded before the request was built"),
                vec![],
            )
        })
    }
}

/// `3750000` → "3.75 MB", `14000000` → "14 MB".
fn mb(bytes: u64) -> String {
    let s = format!("{:.2}", bytes as f64 / 1_000_000.0);
    format!("{} MB", s.trim_end_matches('0').trim_end_matches('.'))
}

/// Base64 length of `n` bytes.
fn encoded_len(n: u64) -> u64 {
    n.div_ceil(3) * 4
}

/// Reads every picture of `req` and checks its type and size, or says clearly why they can't
/// be sent.
pub(crate) async fn load(inner: &Inner, req: &ChatRequest) -> Result<Pictures, CoreError> {
    let mut ids = Vec::new();
    for m in &req.messages {
        for p in &m.content {
            let ContentPart::Image { attachment_id, .. } = p else {
                continue;
            };
            if m.role != Role::User {
                return Err(unavailable(
                    "Only your own messages can carry pictures.",
                    format!("{}: a picture in a {:?} message", inner.id(), m.role),
                    vec![],
                ));
            }
            if !ids.contains(attachment_id) {
                ids.push(attachment_id.clone());
            }
        }
    }
    if ids.is_empty() {
        return Ok(Pictures::default());
    }
    if inner.cfg.kind == crate::ProviderKind::Moonshot {
        return Err(unavailable(
            "Kimi can't read pictures in Almend yet. Choose another model for this chat.",
            format!("{}: pictures aren't sent to Moonshot", inner.id()),
            vec![],
        ));
    }
    let Some(source) = inner.cfg.images.clone() else {
        return Err(unavailable(
            "Pictures can't be sent from here.",
            format!("{}: no picture source", inner.id()),
            vec![],
        ));
    };
    let read = tokio::task::spawn_blocking(move || {
        let mut out = HashMap::new();
        let mut total = 0u64;
        for id in ids {
            let p = source.read(&id)?;
            check(&id, &p)?;
            total += p.base64.len() as u64;
            if total > encoded_len(MAX_REQUEST_PICTURE_BYTES) {
                return Err(unavailable(
                    format!(
                        "The pictures in this chat are too large to send together (the most is \
                         {}). Start a new chat, or edit a message to leave some out.",
                        mb(MAX_REQUEST_PICTURE_BYTES)
                    ),
                    format!("request pictures over {MAX_REQUEST_PICTURE_BYTES} bytes at {id}"),
                    vec![],
                ));
            }
            out.insert(id, p);
        }
        Ok(out)
    })
    .await
    .map_err(|e| {
        unavailable(
            "Couldn't read the chat's pictures.",
            format!("picture read stopped: {e}"),
            vec![],
        )
    })??;
    Ok(Pictures(read))
}

/// One picture's type and size, whatever the source said.
fn check(id: &str, p: &Picture) -> Result<(), CoreError> {
    if !SUPPORTED.contains(&p.mime_type.as_str()) {
        return Err(unavailable(
            format!(
                "“{}” isn't a JPEG, PNG, GIF or WebP picture, so it can't be sent.",
                p.name
            ),
            format!("picture {id}: type {}", p.mime_type),
            vec![],
        ));
    }
    if p.base64.len() as u64 > encoded_len(MAX_PICTURE_BYTES) {
        return Err(too_large(&p.name, id));
    }
    Ok(())
}

/// A picture over [`MAX_PICTURE_BYTES`], named.
pub fn too_large(name: &str, id: &str) -> CoreError {
    unavailable(
        format!(
            "“{name}” is too large to send (the most is {} a picture).",
            mb(MAX_PICTURE_BYTES)
        ),
        format!("picture {id} over {MAX_PICTURE_BYTES} bytes"),
        vec![],
    )
}

/// The wire shape of one picture, per API.
#[derive(Clone, Copy)]
pub(crate) enum Format {
    /// Anthropic Messages: `image` blocks with a Base64 source.
    Anthropic,
    /// OpenAI Chat Completions (and compatible servers): `image_url` with a data URL.
    ChatCompletions,
    /// OpenAI Responses: `input_image` with a data URL.
    Responses,
    /// Gemini: `inlineData` parts.
    Gemini,
}

/// A user message's parts in order, text and pictures, as `format` spells them. Empty text is
/// left out (Anthropic refuses an empty text block).
pub(crate) fn user_parts(
    parts: &[ContentPart],
    pics: &Pictures,
    format: Format,
) -> Result<Vec<Value>, CoreError> {
    let mut out = Vec::new();
    for p in parts {
        match p {
            ContentPart::Text { text } if text.is_empty() => {}
            ContentPart::Text { text } => out.push(match format {
                Format::Anthropic | Format::ChatCompletions => {
                    json!({"type": "text", "text": text})
                }
                Format::Responses => json!({"type": "input_text", "text": text}),
                Format::Gemini => json!({"text": text}),
            }),
            ContentPart::Image { attachment_id, .. } => {
                let Picture {
                    mime_type, base64, ..
                } = pics.get(attachment_id)?;
                out.push(match format {
                    Format::Anthropic => json!({"type": "image", "source": {
                        "type": "base64", "media_type": mime_type, "data": base64}}),
                    Format::ChatCompletions => json!({"type": "image_url", "image_url": {
                        "url": format!("data:{mime_type};base64,{base64}")}}),
                    Format::Responses => json!({"type": "input_image",
                        "image_url": format!("data:{mime_type};base64,{base64}")}),
                    Format::Gemini => {
                        json!({"inlineData": {"mimeType": mime_type, "data": base64}})
                    }
                });
            }
        }
    }
    Ok(out)
}

/// Whether a message has a picture.
pub(crate) fn has_picture(parts: &[ContentPart]) -> bool {
    parts.iter().any(|p| matches!(p, ContentPart::Image { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_types_come_from_the_bytes() {
        assert_eq!(picture_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(picture_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(picture_type(b"GIF89a.."), Some("image/gif"));
        assert_eq!(picture_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(picture_type(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(picture_type(b"<svg xmlns="), None);
        assert_eq!(picture_type(b""), None);
    }

    #[test]
    fn a_missing_picture_is_an_error_not_an_empty_image() {
        let parts = [ContentPart::Image {
            attachment_id: "x".into(),
            mime_type: "image/png".into(),
        }];
        assert!(user_parts(&parts, &Pictures::default(), Format::Anthropic).is_err());
    }

    #[test]
    fn the_caps_fit_the_providers() {
        assert!(encoded_len(MAX_PICTURE_BYTES) <= 5_000_000);
        assert!(encoded_len(MAX_REQUEST_PICTURE_BYTES) < 20_000_000);
        assert_eq!(
            (mb(MAX_PICTURE_BYTES), mb(MAX_REQUEST_PICTURE_BYTES)),
            ("3.75 MB".into(), "14 MB".into())
        );
    }
}

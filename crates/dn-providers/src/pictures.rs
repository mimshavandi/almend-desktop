//! Pictures in a request (#2053): the bytes of a message's [`ContentPart::Image`] parts,
//! read through the app's [`ImageSource`] and sent in each provider's own format.
//!
//! A picture is never dropped or replaced by a note: a request with one fails clearly when
//! the adapter has no source, when the provider can't take pictures here (Kimi), or when a
//! picture is in a message other than the person's.

use crate::adapter::Inner;
use crate::http::unavailable;
use dn_core::CoreError;
use dn_core::chat::{ChatRequest, ContentPart, Role};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Debug;

/// Where an adapter reads a picture's bytes, by the part's `attachment_id`. The app keeps
/// the copies; it answers with them Base64-encoded, or with a typed error.
pub trait ImageSource: Send + Sync + Debug {
    /// Blocking (reads a file): called on the blocking pool.
    fn base64(&self, attachment_id: &str) -> Result<String, CoreError>;
}

/// A request's pictures, Base64 by attachment id. Empty when it has none.
#[derive(Debug, Default)]
pub(crate) struct Pictures(HashMap<String, String>);

impl Pictures {
    fn data(&self, attachment_id: &str) -> &str {
        // `load` read every picture of the request, so each one is here.
        self.0.get(attachment_id).map_or("", String::as_str)
    }
}

/// Reads every picture of `req`, or says clearly why they can't be sent.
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
        ids.into_iter()
            .map(|id| source.base64(&id).map(|b| (id, b)))
            .collect::<Result<HashMap<_, _>, _>>()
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

/// A user message's parts in order, text and pictures, as `format` spells them.
pub(crate) fn user_parts(parts: &[ContentPart], pics: &Pictures, format: Format) -> Vec<Value> {
    parts
        .iter()
        .map(|p| match p {
            ContentPart::Text { text } => match format {
                Format::Anthropic | Format::ChatCompletions => {
                    json!({"type": "text", "text": text})
                }
                Format::Responses => json!({"type": "input_text", "text": text}),
                Format::Gemini => json!({"text": text}),
            },
            ContentPart::Image {
                attachment_id,
                mime_type,
            } => {
                let data = pics.data(attachment_id);
                match format {
                    Format::Anthropic => json!({"type": "image", "source": {
                        "type": "base64", "media_type": mime_type, "data": data}}),
                    Format::ChatCompletions => json!({"type": "image_url", "image_url": {
                        "url": format!("data:{mime_type};base64,{data}")}}),
                    Format::Responses => json!({"type": "input_image",
                        "image_url": format!("data:{mime_type};base64,{data}")}),
                    Format::Gemini => {
                        json!({"inlineData": {"mimeType": mime_type, "data": data}})
                    }
                }
            }
        })
        .collect()
}

/// Whether a message has a picture.
pub(crate) fn has_picture(parts: &[ContentPart]) -> bool {
    parts.iter().any(|p| matches!(p, ContentPart::Image { .. }))
}

//! Search over message text and project files (#1718, design MessageSearch): what the
//! sidebar's Search finds besides titles and names. It is the person's own search of their own
//! data ([`dn_memory::find`]): it doesn't follow the memory switches, never shows an incognito
//! or deleted chat, and sends nothing anywhere (the question's embedding is made by the local
//! model).

use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use dn_memory::find::{self, FileHit, MessageHit};

/// What a search found, best first, and how it ranked.
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct MessageSearchResult {
    pub messages: Vec<MessageHit>,
    pub files: Vec<FileHit>,
    /// Words and close meanings (the embedding model answered the question too), or words only.
    pub meanings: bool,
}

fn failed(e: impl std::fmt::Display) -> IpcError {
    tracing::warn!("message search: {e}");
    IpcError::new(
        "message_search",
        "Messages couldn't be searched. Try again, or check the search model in Settings › Models.",
    )
}

/// Message text and project files that match `query`. An empty question finds nothing.
#[tauri::command]
pub async fn search_messages(
    state: AppStateRef<'_>,
    query: String,
) -> IpcResult<MessageSearchResult> {
    crate::commands::blocking(&state, move |s| {
        // The question's embedding, made without holding the database. A model that is there
        // but fails is an error, never words-only search instead.
        let qv = crate::knowledge::query_vector(s, &query).map_err(failed)?;
        let found = find::search(&*s.db()?, &query, qv.as_ref()).map_err(failed)?;
        Ok(MessageSearchResult {
            messages: found.messages,
            files: found.files,
            meanings: qv.is_some(),
        })
    })
    .await
}

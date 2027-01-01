//! Search over message text and project files (#1718, design MessageSearch): what the
//! sidebar's Search finds besides titles and names. It is the person's own search of their own
//! data ([`dn_memory::find`]): it doesn't follow the memory switches, never shows an incognito
//! or deleted chat, and sends nothing anywhere (the question's embedding is made by the local
//! model).

use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use dn_knowledge::QueryVector;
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
        // The question's embedding, made without holding the database.
        let vector = crate::knowledge::query_vector(s, &query);
        answer(vector, |qv| {
            find::search(
                &*s.db()?,
                &query,
                qv,
                &crate::knowledge::message_holds_secret,
            )
            .map_err(failed)
        })
    })
    .await
}

/// A model that is there but fails to embed the question is an error: `find` is never asked,
/// so the person never gets words-only results presented as the whole answer.
fn answer(
    vector: Result<Option<QueryVector>, String>,
    find: impl FnOnce(Option<&QueryVector>) -> IpcResult<find::Found>,
) -> IpcResult<MessageSearchResult> {
    let qv = vector.map_err(failed)?;
    let found = find(qv.as_ref())?;
    Ok(MessageSearchResult {
        messages: found.messages,
        files: found.files,
        meanings: qv.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_search_model_is_an_error_and_the_words_are_not_searched_instead() {
        let mut asked = false;
        let err = answer(Err("model failed".into()), |_| {
            asked = true;
            Ok(find::Found::default())
        })
        .unwrap_err();
        assert_eq!(err.code, "message_search");
        assert!(err.message.contains("search model"), "{}", err.message);
        assert!(!asked, "find ran although the model failed");
    }

    #[test]
    fn without_a_search_model_the_words_are_searched_and_it_says_so() {
        let found = answer(Ok(None), |qv| {
            assert!(qv.is_none());
            Ok(find::Found::default())
        })
        .unwrap();
        assert!(!found.meanings);
    }

    #[test]
    fn with_a_search_model_the_question_vector_is_passed_and_it_says_so() {
        let qv = QueryVector {
            model_id: "m".into(),
            values: vec![1.0, 0.0],
        };
        let found = answer(Ok(Some(qv)), |qv| {
            assert_eq!(qv.map(|q| q.values.len()), Some(2));
            Ok(find::Found::default())
        })
        .unwrap();
        assert!(found.meanings);
    }

    #[test]
    fn a_failing_search_is_the_same_error() {
        let err = answer(Ok(None), |_| Err(failed("db"))).unwrap_err();
        assert_eq!(err.code, "message_search");
    }
}

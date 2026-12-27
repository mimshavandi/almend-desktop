//! The person's own search over their chats and their projects' files (#1718): what the
//! sidebar's Search finds besides titles. It reads the same index as `search_chats`
//! ([`crate::chats`]) but is not the model reading:
//!
//! - **No memory scopes.** It follows neither the account's memory switch nor a project's "Use
//!   account memory": the chats are the person's own, and nothing leaves this computer.
//! - **Never** an incognito chat (not indexed, and checked again here), a deleted chat or
//!   project, or a tool's result (not indexed). The chat asking doesn't exist: there is none.
//! - **A hit is traced to its message** through the lines of the transcript ([`chats::entries`]),
//!   so the chat can scroll to it. The snippet is cut from the message as it is now, not from the
//!   index's chunk, so it always matches what the chat shows.
//! - **Close meanings** come from the question's embedding when the caller has one, as for
//!   `search_chats` (hybrid ranking in [`Index::search_with`]).

use crate::chats::{self, Entry};
use dn_core::Id;
use dn_knowledge::{Index, QueryVector};
use dn_store::chat::{self as chat_store, Conversation};
use dn_store::project as project_store;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// Message hits and file hits returned at most, each.
pub const MAX_HITS: usize = 30;
/// Messages taken from one chunk of one chat at most: a chat that says the word again and
/// again doesn't fill the list.
const PER_CHUNK: usize = 3;
/// The snippet's length in characters, and how far before the match it starts.
const SNIPPET_CHARS: usize = 140;
const SNIPPET_LEAD: usize = 40;

/// A message found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MessageHit {
    pub conversation_id: Id,
    pub message_id: Id,
    pub chat_title: String,
    /// The name of the project the chat is in.
    pub project: Option<String>,
    /// Written by the person (else by Almend).
    pub from_person: bool,
    /// Up to [`SNIPPET_CHARS`] characters of the message around the first match, on one line,
    /// with `…` where it is cut. The caller marks the matching words.
    pub snippet: String,
    pub at: i64,
}

/// A project's file found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileHit {
    pub project_id: Id,
    pub project: String,
    pub file_name: String,
    pub snippet: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Found {
    pub messages: Vec<MessageHit>,
    pub files: Vec<FileHit>,
}

/// Searches every live, non-incognito chat's messages and every live project's files for
/// `query`, best first. `query_vector` is the question's embedding (`None`: words only).
pub fn search(
    conn: &Connection,
    query: &str,
    query_vector: Option<&QueryVector>,
) -> crate::chats::Result<Found> {
    let words = fold_words(query);
    if words.is_empty() {
        return Ok(Found::default());
    }
    let index = Index::new(conn);
    let projects = project_store::list_projects(conn)?;
    let project_name = |id: Id| {
        projects
            .iter()
            .find(|p| p.project.id == id)
            .map(|p| p.project.name.clone())
    };

    // Chats.
    let chat_sources: Vec<String> = chat_store::list_conversations(conn)?
        .into_iter()
        .filter(|c| !c.incognito)
        .map(|c| chats::source_id(c.id))
        .collect();
    let refs: Vec<&str> = chat_sources.iter().map(String::as_str).collect();
    let mut messages: Vec<MessageHit> = Vec::new();
    // Each chat's messages are read once, however many of its chunks were found.
    let mut seen: HashMap<Id, Option<(Conversation, Vec<Entry>)>> = HashMap::new();
    for h in index.search_with(&refs, query, MAX_HITS * 2, query_vector)? {
        let Some(id) = parse_id(&h.file_id) else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(id) {
            slot.insert(load_chat(conn, id)?);
        }
        // `None`: the chat has been deleted, or made incognito, since it was indexed.
        let Some((c, all)) = seen.get(&id).and_then(Option::as_ref) else {
            continue;
        };
        let in_chunk: Vec<&Entry> = all
            .iter()
            .filter(|e| e.end_line >= h.start_line && e.start_line <= h.end_line)
            .collect();
        // The messages of the chunk that hold the words. With none, a chunk found by its meaning
        // alone (there is a vector) gives its first message; without a vector the chunk matched
        // on something that isn't in a message (the "Person:" and "Almend:" labels the index
        // holds) or on a message that changed since, and gives nothing.
        let mut chosen: Vec<&Entry> = in_chunk
            .iter()
            .copied()
            .filter(|e| first_match(&e.text, &words).is_some())
            .take(PER_CHUNK)
            .collect();
        if chosen.is_empty() && query_vector.is_some() {
            chosen.extend(in_chunk.first().copied());
        }
        for e in chosen {
            if messages.iter().any(|m| m.message_id == e.message_id) {
                continue;
            }
            messages.push(MessageHit {
                conversation_id: c.id,
                message_id: e.message_id,
                chat_title: c.title.clone(),
                project: c.project_id.and_then(project_name),
                from_person: e.from_person,
                snippet: snippet(&e.text, &words),
                at: e.created_at,
            });
        }
        if messages.len() >= MAX_HITS {
            messages.truncate(MAX_HITS);
            break;
        }
    }

    // Files of projects that exist.
    let project_sources: Vec<String> = projects.iter().map(|p| p.project.id.to_string()).collect();
    let refs: Vec<&str> = project_sources.iter().map(String::as_str).collect();
    let mut files: Vec<FileHit> = Vec::new();
    for h in index.search_with(&refs, query, MAX_HITS * 2, query_vector)? {
        let Some(project_id) = parse_id(&h.source_id) else {
            continue;
        };
        let Some(project) = project_name(project_id) else {
            continue;
        };
        if files
            .iter()
            .any(|f| f.project_id == project_id && f.file_name == h.display_path)
        {
            continue;
        }
        files.push(FileHit {
            project_id,
            project,
            file_name: h.display_path.clone(),
            snippet: snippet(&h.text, &words),
        });
        if files.len() == MAX_HITS {
            break;
        }
    }
    Ok(Found { messages, files })
}

/// A live chat that isn't incognito, with its messages as the index holds them.
fn load_chat(conn: &Connection, id: Id) -> chats::Result<Option<(Conversation, Vec<Entry>)>> {
    match chat_store::get_conversation(conn, id) {
        Ok(c) if !c.incognito => {
            let entries = chats::entries(conn, &c)?;
            Ok(Some((c, entries)))
        }
        Ok(_) | Err(dn_store::StoreError::NotFound(_)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn parse_id(s: &str) -> Option<Id> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
}

/// One character, lowercased and without its accent, so "Café" and "cafe" meet. Always one
/// character, so positions in the folded text are positions in the original.
fn fold_char(c: char) -> char {
    std::iter::once(c)
        .nfd()
        .find(|d| !unicode_normalization::char::is_combining_mark(*d))
        .and_then(|d| d.to_lowercase().next())
        // A final sigma is a sigma, as in the index and in the page.
        .map(|d| if d == 'ς' { 'σ' } else { d })
        .unwrap_or(c)
}

fn fold(text: &str) -> Vec<char> {
    text.chars().map(fold_char).collect()
}

/// The words of a question, folded: split where the index splits them (anything that isn't a
/// letter or a digit).
fn fold_words(query: &str) -> Vec<Vec<char>> {
    let mut out: Vec<Vec<char>> = Vec::new();
    for w in query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(32)
    {
        let w = fold(w);
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The character position of the first word of `text` that is one of `words`. Whole words, as
/// the index finds them: "art" is not in "party".
fn first_match(text: &str, words: &[Vec<char>]) -> Option<usize> {
    let folded = fold(text);
    let mut at = 0;
    while at < folded.len() {
        if !folded[at].is_alphanumeric() {
            at += 1;
            continue;
        }
        let len = folded[at..]
            .iter()
            .take_while(|c| c.is_alphanumeric())
            .count();
        if words.iter().any(|w| w.as_slice() == &folded[at..at + len]) {
            return Some(at);
        }
        at += len;
    }
    None
}

/// About [`SNIPPET_CHARS`] characters of `text` around the first match, as one line, cut at
/// word edges, with `…` where it is cut. With no match (a close meaning), its start.
fn snippet(text: &str, words: &[Vec<char>]) -> String {
    let one: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let at = {
        let joined: String = one.iter().collect();
        first_match(&joined, words).unwrap_or(0)
    };
    let mut start = at.saturating_sub(SNIPPET_LEAD);
    if start > 0 {
        // Begin at a word: the next space within a few characters, else where it is.
        let space = one[start..].iter().take(20).position(|c| *c == ' ');
        if let Some(p) = space.filter(|p| start + p < at) {
            start += p + 1;
        }
    }
    let mut end = (start + SNIPPET_CHARS).min(one.len());
    if end < one.len() {
        // End at a word: the last space within a few characters, else where it is.
        let space = one[..end].iter().rev().take(20).position(|c| *c == ' ');
        if let Some(p) = space.filter(|p| end - 1 - p > at) {
            end -= p + 1;
        }
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&one[start..end]);
    if end < one.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scope, Settings};
    use dn_store::chat::NewMessage;

    fn db() -> Connection {
        let c = dn_store::open_in_memory(&[dn_store::MigrationSet::new(
            "knowledge",
            dn_knowledge::migrations(),
        )])
        .unwrap();
        for m in crate::migrations() {
            c.execute_batch(m).unwrap();
        }
        c
    }

    fn chat(c: &Connection, title: &str, project: Option<Id>, incognito: bool) -> Id {
        chat_store::create_conversation_with(c, title, project, incognito)
            .unwrap()
            .id
    }

    fn say(c: &Connection, chat: Id, text: &str) -> Id {
        chat_store::add_message(c, chat, NewMessage::user_text(text))
            .unwrap()
            .id
    }

    #[test]
    fn a_hit_names_its_message_among_many_and_its_snippet_is_cut_around_the_match() {
        let c = db();
        let a = chat(&c, "Garden plan", None, false);
        say(&c, a, "What can I grow on a north-facing balcony?");
        let long = format!(
            "{} the tomato leaves are curling at the edges, is that too much water? {}",
            "word ".repeat(40),
            "more ".repeat(40)
        );
        let hit = say(&c, a, &long);
        say(&c, a, "Great, and how big a pot?");
        chats::index_chat(&c, a, None).unwrap();
        let found = search(&c, "Tomato", None).unwrap();
        assert_eq!(found.messages.len(), 1);
        let m = &found.messages[0];
        assert_eq!((m.conversation_id, m.message_id), (a, hit));
        assert_eq!(m.chat_title, "Garden plan");
        assert!(m.from_person);
        assert!(
            m.snippet.contains("tomato leaves are curling"),
            "{}",
            m.snippet
        );
        assert!(m.snippet.starts_with('…') && m.snippet.ends_with('…'));
        assert!(
            m.snippet.chars().count() <= SNIPPET_CHARS + 2,
            "{}",
            m.snippet
        );
        assert!(!m.snippet.contains('\n'));
    }

    #[test]
    fn the_labels_in_the_index_are_not_message_text() {
        let c = db();
        let a = chat(&c, "Hello", None, false);
        say(&c, a, "hello there");
        chats::index_chat(&c, a, None).unwrap();
        // The index holds "Person: hello there"; no message says "person" or "almend".
        assert!(search(&c, "person", None).unwrap().messages.is_empty());
        assert!(search(&c, "almend", None).unwrap().messages.is_empty());
    }

    #[test]
    fn whole_words_only_so_a_part_of_a_word_is_not_a_hit() {
        let c = db();
        let a = chat(&c, "Words", None, false);
        say(&c, a, "a party on Friday");
        let art = say(&c, a, "the art of the deal");
        chats::index_chat(&c, a, None).unwrap();
        let found = search(&c, "art", None).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].message_id, art);
    }

    #[test]
    fn a_word_with_an_underscore_is_two_words_as_in_the_index() {
        let c = db();
        let a = chat(&c, "Names", None, false);
        let m = say(&c, a, "call foo bar later");
        chats::index_chat(&c, a, None).unwrap();
        let found = search(&c, "foo_bar", None).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].message_id, m);
    }

    #[test]
    fn accents_and_capitals_are_ignored() {
        let c = db();
        let a = chat(&c, "Trip", None, false);
        say(&c, a, "Un café à Lisbonne");
        chats::index_chat(&c, a, None).unwrap();
        assert_eq!(search(&c, "CAFE", None).unwrap().messages.len(), 1);
    }

    #[test]
    fn an_incognito_chat_is_never_found_even_if_it_got_into_the_index() {
        let c = db();
        let inc = chat(&c, "Secret", None, true);
        say(&c, inc, "the surprise party is on Friday");
        // Not indexed at all…
        chats::index_chat(&c, inc, None).unwrap();
        assert!(search(&c, "surprise", None).unwrap().messages.is_empty());
        // …and not shown even when an entry exists: put its text in the index directly.
        Index::new(&c)
            .sync_source(
                &chats::source_id(inc),
                &[dn_knowledge::SourceFile {
                    file_id: inc.to_string(),
                    display_path: inc.to_string(),
                    content: b"Person: the surprise party is on Friday\n\n".to_vec(),
                }],
                None,
            )
            .unwrap();
        assert!(search(&c, "surprise", None).unwrap().messages.is_empty());
    }

    #[test]
    fn a_deleted_chat_is_not_found_before_or_after_its_entry_leaves_the_index() {
        let c = db();
        let a = chat(&c, "Dentist", None, false);
        say(&c, a, "I need a dentist in Lisbon");
        chats::index_chat(&c, a, None).unwrap();
        assert_eq!(search(&c, "dentist", None).unwrap().messages.len(), 1);
        chat_store::delete_conversation(&c, a).unwrap();
        // The index still holds it until the background worker catches up.
        assert!(search(&c, "dentist", None).unwrap().messages.is_empty());
        chats::index_chat(&c, a, None).unwrap();
        assert!(search(&c, "dentist", None).unwrap().messages.is_empty());
    }

    #[test]
    fn tool_results_are_not_found() {
        let c = db();
        let a = chat(&c, "Mail", None, false);
        say(&c, a, "check my mail");
        chat_store::add_message(
            &c,
            a,
            NewMessage::tool_result("call1", "Mail from Bob: the password is hunter2"),
        )
        .unwrap();
        chats::index_chat(&c, a, None).unwrap();
        assert!(search(&c, "hunter2", None).unwrap().messages.is_empty());
    }

    #[test]
    fn it_ignores_the_memory_switches_and_every_chat_is_searched() {
        let c = db();
        let p = project_store::create_project(&c, "Trips").unwrap();
        let acct = chat(&c, "Account chat", None, false);
        let proj = chat(&c, "Project chat", Some(p.id), false);
        say(&c, acct, "remember the lighthouse");
        say(&c, proj, "the lighthouse is in Porto");
        chats::index_chat(&c, acct, None).unwrap();
        chats::index_chat(&c, proj, None).unwrap();
        crate::set_settings(
            &c,
            &Scope::Account,
            Settings {
                enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        crate::set_settings(
            &c,
            &Scope::Project(p.id.to_string()),
            Settings {
                use_account: false,
                ..Default::default()
            },
        )
        .unwrap();
        let found = search(&c, "lighthouse", None).unwrap();
        assert_eq!(found.messages.len(), 2);
        let in_project = found
            .messages
            .iter()
            .find(|m| m.conversation_id == proj)
            .unwrap();
        assert_eq!(in_project.project.as_deref(), Some("Trips"));
    }

    #[test]
    fn project_files_are_found_with_their_project_and_a_deleted_project_is_not() {
        let c = db();
        let p = project_store::create_project(&c, "Garden").unwrap();
        Index::new(&c)
            .sync_source(
                &p.id.to_string(),
                &[dn_knowledge::SourceFile {
                    file_id: "f1".into(),
                    display_path: "seed-list.md".into(),
                    content: b"tomato, basil, mint\n".to_vec(),
                }],
                None,
            )
            .unwrap();
        let found = search(&c, "basil", None).unwrap();
        assert_eq!(found.files.len(), 1);
        assert_eq!(found.files[0].project, "Garden");
        assert_eq!(found.files[0].file_name, "seed-list.md");
        project_store::delete_project(&c, p.id).unwrap();
        assert!(search(&c, "basil", None).unwrap().files.is_empty());
    }

    #[test]
    fn an_empty_question_finds_nothing() {
        let c = db();
        assert_eq!(search(&c, "  ", None).unwrap(), Found::default());
        assert_eq!(search(&c, "?!", None).unwrap(), Found::default());
    }
}

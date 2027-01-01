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
/// A hit found by its meaning alone (no message of it holds a word of the question) counts only
/// among the first [`MEANING_WINDOW`] results, and at most [`MEANING_ONLY_MAX`] of them are
/// shown: without a floor every question would fill the list with loosely related messages.
const MEANING_WINDOW: usize = 10;
const MEANING_ONLY_MAX: usize = 5;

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
/// `query`, best first. `query_vector` is the question's embedding (`None`: words only). A message for which
/// `hold` is true is never returned.
pub fn search(
    conn: &Connection,
    query: &str,
    query_vector: Option<&QueryVector>,
    hold: &dyn Fn(&str) -> bool,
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
    let mut meaning_only = 0;
    // Each chat's messages are read once, however many of its chunks were found.
    let mut seen: HashMap<Id, Option<(Conversation, Vec<Entry>)>> = HashMap::new();
    for (position, h) in index
        .search_with(&refs, query, MAX_HITS * 2, query_vector)?
        .into_iter()
        .enumerate()
    {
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
            // A message that holds a key, token or password is never chosen or quoted: the
            // index left it out, and its neighbour's chunk must not bring it back (#1244).
            .filter(|e| !hold(&e.text))
            .collect();
        // The messages of the chunk that hold the words. With none, a chunk found by its meaning
        // alone (there is a vector) gives the message that begins in it, if it is still the
        // message the index read: within the window and the cap above. Without a vector the chunk
        // matched on something that isn't in a message (the "Person:" and "Almend:" labels the
        // index holds) or on a message that changed since, and gives nothing.
        let mut chosen: Vec<&Entry> = in_chunk
            .iter()
            .copied()
            .filter(|e| first_match(&e.text, &words).is_some())
            .take(PER_CHUNK)
            .collect();
        let by_meaning = chosen.is_empty();
        if by_meaning
            && query_vector.is_some()
            && position < MEANING_WINDOW
            && meaning_only < MEANING_ONLY_MAX
        {
            let begins = in_chunk
                .iter()
                .copied()
                .find(|e| e.start_line >= h.start_line && still_in(&h.text, &e.text));
            chosen.extend(begins);
        }
        if by_meaning && !chosen.is_empty() {
            meaning_only += 1;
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

    // Files of projects that exist: a file deleted from a live project has no hit either, and a
    // file is named as it is now.
    let live_files: HashMap<String, String> = project_store::list_all_files(conn)?
        .into_iter()
        .map(|f| (f.id.to_string(), f.name))
        .collect();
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
        let Some(file_name) = live_files.get(&h.file_id) else {
            continue;
        };
        if files
            .iter()
            .any(|f| f.project_id == project_id && &f.file_name == file_name)
        {
            continue;
        }
        files.push(FileHit {
            project_id,
            project,
            file_name: file_name.clone(),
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

/// Whether the first line of `message` is in the index's `chunk`: the message hasn't been edited
/// since the chat was indexed, so what the chunk means is still what the message says.
fn still_in(chunk: &str, message: &str) -> bool {
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = words(message.lines().next().unwrap_or(""));
    let line: String = line.chars().take(60).collect();
    !line.is_empty() && words(chunk).contains(&line)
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

/// `text` without Markdown's markers, as one line: the quote `>`, heading `#`, list bullets and
/// task boxes at the start of a line, code-fence lines, backticks, `*` and `~~` emphasis, `_`
/// emphasis at a word's edge (`snake_case` keeps its underscores), and links and images down to
/// their text. A snippet shows what was said, not how it was typed.
fn strip_markdown(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut l = line.trim_start();
        if l.starts_with("```") || l.starts_with("~~~") {
            continue;
        }
        while let Some(rest) = l.strip_prefix('>') {
            l = rest.trim_start();
        }
        let hashes = l.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && l[hashes..].starts_with(' ') {
            l = l[hashes..].trim_start();
        }
        if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|p| l.strip_prefix(p)) {
            l = rest.trim_start();
        } else {
            let digits = l.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 {
                let after = &l[digits..];
                if let Some(rest) = after
                    .strip_prefix(". ")
                    .or_else(|| after.strip_prefix(") "))
                {
                    l = rest.trim_start();
                }
            }
        }
        for task in ["[ ] ", "[x] ", "[X] "] {
            if let Some(rest) = l.strip_prefix(task) {
                l = rest.trim_start();
            }
        }
        let line = strip_inline(l);
        if !line.trim().is_empty() {
            lines.push(line);
        }
    }
    lines.join(" ")
}

/// The inline half of [`strip_markdown`].
fn strip_inline(line: &str) -> String {
    let c: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            // `![alt](url)` and `[text](url)`: the text stays, the address goes.
            '!' if c.get(i + 1) == Some(&'[') => i += 1,
            '[' => {
                let close = c[i + 1..].iter().position(|x| *x == ']').map(|p| i + 1 + p);
                match close {
                    Some(close) if c.get(close + 1) == Some(&'(') => {
                        if let Some(end) = c[close + 2..].iter().position(|x| *x == ')') {
                            out.extend(&c[i + 1..close]);
                            i = close + 2 + end + 1;
                            continue;
                        }
                        out.push('[');
                        i += 1;
                    }
                    _ => {
                        out.push('[');
                        i += 1;
                    }
                }
            }
            '`' | '*' => i += 1,
            '~' if c.get(i + 1) == Some(&'~') => i += 2,
            '_' => {
                // A `_` between letters or digits is part of the word.
                let inside = i > 0
                    && c[i - 1].is_alphanumeric()
                    && c.get(i + 1).is_some_and(|n| n.is_alphanumeric());
                if inside {
                    out.push('_');
                }
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// About [`SNIPPET_CHARS`] characters of `text` around the first match, as one line without
/// Markdown markers, cut at word edges, with `…` where it is cut. With no match (a close
/// meaning), its start.
fn snippet(text: &str, words: &[Vec<char>]) -> String {
    let one: Vec<char> = strip_markdown(text)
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
    fn a_snippet_shows_what_was_said_not_the_markdown_it_was_typed_in() {
        // A reply that quotes: no ">" markers, one line.
        assert_eq!(
            strip_markdown("> Which tomato leaves curl?\n>\n> Today is warm."),
            "Which tomato leaves curl? Today is warm."
        );
        assert_eq!(
            strip_markdown("## Plan\n\n### Water\nDaily."),
            "Plan Water Daily."
        );
        assert_eq!(
            strip_markdown("- one\n* two\n+ three\n1. four\n2) five\n- [x] six\n- [ ] seven"),
            "one two three four five six seven"
        );
        assert_eq!(
            strip_markdown("Use **bold**, *slanted*, ~~gone~~ and `code`, __strong__ and _soft_."),
            "Use bold, slanted, gone and code, strong and soft."
        );
        assert_eq!(
            strip_markdown("```rust\nlet tomato_count = 3;\n```\nafter"),
            "let tomato_count = 3; after"
        );
        // snake_case, a hash that isn't a heading and a number that isn't a list keep their characters.
        assert_eq!(
            strip_markdown("set max_tokens, see #12 and 2026 is the year\n#hashtag"),
            "set max_tokens, see #12 and 2026 is the year #hashtag"
        );
        assert_eq!(
            strip_markdown(
                "see [the guide](https://example.com/a_b) and ![a pot](pot.png) [not a link"
            ),
            "see the guide and a pot [not a link"
        );
        // The snippet is cut from the stripped text, around the match.
        let words = vec!["tomato".chars().collect::<Vec<_>>()];
        assert_eq!(
            snippet(
                "> Which tomato leaves curl?\n>\n> **Today** is warm.",
                &words
            ),
            "Which tomato leaves curl? Today is warm."
        );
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
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        let found = search(&c, "Tomato", None, &|_| false).unwrap();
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
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        // The index holds "Person: hello there"; no message says "person" or "almend".
        assert!(
            search(&c, "person", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
        assert!(
            search(&c, "almend", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    fn whole_words_only_so_a_part_of_a_word_is_not_a_hit() {
        let c = db();
        let a = chat(&c, "Words", None, false);
        say(&c, a, "a party on Friday");
        let art = say(&c, a, "the art of the deal");
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        let found = search(&c, "art", None, &|_| false).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].message_id, art);
    }

    #[test]
    fn a_word_with_an_underscore_is_two_words_as_in_the_index() {
        let c = db();
        let a = chat(&c, "Names", None, false);
        let m = say(&c, a, "call foo bar later");
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        let found = search(&c, "foo_bar", None, &|_| false).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].message_id, m);
    }

    #[test]
    fn accents_and_capitals_are_ignored() {
        let c = db();
        let a = chat(&c, "Trip", None, false);
        say(&c, a, "Un café à Lisbonne");
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        assert_eq!(
            search(&c, "CAFE", None, &|_| false).unwrap().messages.len(),
            1
        );
    }

    #[test]
    fn an_incognito_chat_is_never_found_even_if_it_got_into_the_index() {
        let c = db();
        let inc = chat(&c, "Secret", None, true);
        say(&c, inc, "the surprise party is on Friday");
        // Not indexed at all…
        chats::index_chat(&c, inc, None, &|_| false).unwrap();
        assert!(
            search(&c, "surprise", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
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
        assert!(
            search(&c, "surprise", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    fn a_deleted_chat_is_not_found_before_or_after_its_entry_leaves_the_index() {
        let c = db();
        let a = chat(&c, "Dentist", None, false);
        say(&c, a, "I need a dentist in Lisbon");
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        assert_eq!(
            search(&c, "dentist", None, &|_| false)
                .unwrap()
                .messages
                .len(),
            1
        );
        chat_store::delete_conversation(&c, a).unwrap();
        // The index still holds it until the background worker catches up.
        assert!(
            search(&c, "dentist", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        assert!(
            search(&c, "dentist", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    fn a_held_message_next_to_a_match_is_never_chosen_or_quoted() {
        let c = db();
        let a = chat(&c, "Site", None, false);
        say(&c, a, "how do I deploy the site?");
        say(&c, a, "deploy with CANARYSECRET please");
        let hold = |t: &str| t.contains("CANARYSECRET");
        chats::index_chat(&c, a, None, &hold).unwrap();
        let found = search(&c, "deploy", None, &hold).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert!(!found.messages[0].snippet.contains("CANARYSECRET"));
        assert!(
            search(&c, "CANARYSECRET", None, &hold)
                .unwrap()
                .messages
                .is_empty()
        );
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
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        assert!(
            search(&c, "hunter2", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    fn it_ignores_the_memory_switches_and_every_chat_is_searched() {
        let c = db();
        let p = project_store::create_project(&c, "Trips").unwrap();
        let acct = chat(&c, "Account chat", None, false);
        let proj = chat(&c, "Project chat", Some(p.id), false);
        say(&c, acct, "remember the lighthouse");
        say(&c, proj, "the lighthouse is in Porto");
        chats::index_chat(&c, acct, None, &|_| false).unwrap();
        chats::index_chat(&c, proj, None, &|_| false).unwrap();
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
        let found = search(&c, "lighthouse", None, &|_| false).unwrap();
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
        let seeds = project_file(&c, p.id, "seed-list.md");
        Index::new(&c)
            .sync_source(
                &p.id.to_string(),
                &[dn_knowledge::SourceFile {
                    file_id: seeds.id.to_string(),
                    display_path: "seed-list.md".into(),
                    content: b"tomato, basil, mint\n".to_vec(),
                }],
                None,
            )
            .unwrap();
        let found = search(&c, "basil", None, &|_| false).unwrap();
        assert_eq!(found.files.len(), 1);
        assert_eq!(found.files[0].project, "Garden");
        assert_eq!(found.files[0].file_name, "seed-list.md");
        project_store::delete_project(&c, p.id).unwrap();
        assert!(
            search(&c, "basil", None, &|_| false)
                .unwrap()
                .files
                .is_empty()
        );
    }

    fn project_file(c: &Connection, project: Id, name: &str) -> dn_store::project::ProjectFile {
        dn_store::project::add_file(
            c,
            project,
            dn_store::project::NewProjectFile {
                id: Id::new(),
                name: name.into(),
                media_type: "text/markdown".into(),
                size: 10,
                sha256: "0".repeat(64),
                source_path: None,
            },
            100,
        )
        .unwrap()
    }

    #[test]
    fn a_file_deleted_from_a_live_project_is_not_found_while_the_index_still_holds_it() {
        let c = db();
        let p = project_store::create_project(&c, "Garden").unwrap();
        let keep = project_file(&c, p.id, "keep.md");
        let gone = project_file(&c, p.id, "gone.md");
        // One source holds both files; sync_source replaces a source's files, so index both at once.
        Index::new(&c)
            .sync_source(
                &p.id.to_string(),
                &[
                    dn_knowledge::SourceFile {
                        file_id: keep.id.to_string(),
                        display_path: keep.name.clone(),
                        content: b"basil on the left\n".to_vec(),
                    },
                    dn_knowledge::SourceFile {
                        file_id: gone.id.to_string(),
                        display_path: gone.name.clone(),
                        content: b"basil on the right\n".to_vec(),
                    },
                ],
                None,
            )
            .unwrap();
        let names = |f: &Found| {
            let mut n: Vec<String> = f.files.iter().map(|h| h.file_name.clone()).collect();
            n.sort();
            n
        };
        assert_eq!(
            names(&search(&c, "basil", None, &|_| false).unwrap()),
            ["gone.md", "keep.md"]
        );
        project_store::delete_file(&c, p.id, gone.id).unwrap();
        assert_eq!(
            names(&search(&c, "basil", None, &|_| false).unwrap()),
            ["keep.md"]
        );
    }

    #[test]
    fn a_chat_in_a_deleted_project_is_not_found_while_the_index_still_holds_it() {
        let c = db();
        let p = project_store::create_project(&c, "Garden").unwrap();
        let a = chat(&c, "Beds", Some(p.id), false);
        say(&c, a, "the basil needs more sun");
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        let found = search(&c, "basil", None, &|_| false).unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].project.as_deref(), Some("Garden"));
        project_store::delete_project(&c, p.id).unwrap();
        assert!(
            search(&c, "basil", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    fn an_incognito_chat_with_an_entry_in_the_index_is_hidden_and_the_indexing_the_app_runs_removes_it()
     {
        // The store refuses to turn a chat incognito later ("from its creation, or never"), so an
        // entry can only be there from before the chat was incognito or from a bug: put one in.
        let c = db();
        let a = chat(&c, "Plans", None, true);
        say(&c, a, "the surprise party is on Friday");
        Index::new(&c)
            .sync_source(
                &chats::source_id(a),
                &[dn_knowledge::SourceFile {
                    file_id: a.to_string(),
                    display_path: a.to_string(),
                    content: b"Person: the surprise party is on Friday\n\n".to_vec(),
                }],
                None,
            )
            .unwrap();
        assert!(
            search(&c, "surprise", None, &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
        chats::index_chat(&c, a, None, &|_| false).unwrap();
        let held: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM knowledge_files WHERE source_id = ?1",
                [chats::source_id(a)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(held, 0);
    }

    /// Chunks about flights are near the question's vector; everything else is far from it.
    struct Topic;
    impl dn_knowledge::Embedder for Topic {
        fn model_id(&self) -> &str {
            "topic"
        }
        fn dimension(&self) -> usize {
            2
        }
        fn embed(
            &self,
            texts: &[String],
            _: dn_knowledge::EmbedKind,
        ) -> std::result::Result<Vec<Vec<f32>>, String> {
            Ok(texts
                .iter()
                .map(|t| {
                    if t.to_lowercase().contains("flight") {
                        vec![1.0, 0.0]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect())
        }
    }

    fn flight_question() -> QueryVector {
        QueryVector {
            model_id: "topic".into(),
            values: vec![1.0, 0.0],
        }
    }

    #[test]
    fn a_meaning_finds_a_message_with_no_word_of_the_question_but_only_a_few() {
        let c = db();
        for n in 0..8 {
            let a = chat(&c, &format!("Trip {n}"), None, false);
            say(
                &c,
                a,
                &format!("My flight {n} leaves at 07:40 from gate B12"),
            );
            chats::index_chat(&c, a, Some(&Topic), &|_| false).unwrap();
        }
        let q = "when does the plane depart";
        assert!(search(&c, q, None, &|_| false).unwrap().messages.is_empty());
        let found = search(&c, q, Some(&flight_question()), &|_| false).unwrap();
        assert_eq!(found.messages.len(), MEANING_ONLY_MAX);
        assert!(found.messages.iter().all(|m| m.snippet.contains("flight")));
    }

    #[test]
    fn a_message_edited_since_the_chat_was_indexed_is_not_a_meaning_hit() {
        let c = db();
        let a = chat(&c, "Trip", None, false);
        say(&c, a, "My flight leaves at 07:40 from gate B12");
        // The index read another text for this message (as after an edit).
        Index::new(&c)
            .sync_source(
                &chats::source_id(a),
                &[dn_knowledge::SourceFile {
                    file_id: a.to_string(),
                    display_path: a.to_string(),
                    content: b"Person: the flight was moved to Tuesday\n\n".to_vec(),
                }],
                Some(&Topic),
            )
            .unwrap();
        let q = "when does the plane depart";
        assert!(
            search(&c, q, Some(&flight_question()), &|_| false)
                .unwrap()
                .messages
                .is_empty()
        );
        // Indexed again, it is the message and is found.
        chats::index_chat(&c, a, Some(&Topic), &|_| false).unwrap();
        assert_eq!(
            search(&c, q, Some(&flight_question()), &|_| false)
                .unwrap()
                .messages
                .len(),
            1
        );
    }

    #[test]
    fn an_empty_question_finds_nothing() {
        let c = db();
        assert_eq!(
            search(&c, "  ", None, &|_| false).unwrap(),
            Found::default()
        );
        assert_eq!(
            search(&c, "?!", None, &|_| false).unwrap(),
            Found::default()
        );
    }
}

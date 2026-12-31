//! Knowledge search over a project's files (#116, dn-knowledge, ADR-0007).
//!
//! - **Index.** A background worker keeps dn-knowledge in step with Projects: a full reconcile
//!   at start, then the projects [`files_changed`] names. It reads only the app's local copies
//!   (`<data dir>/project-files`, through [`dn_store::project::file_path`]); files are
//!   immutable, so a file id identifies its bytes. Files over dn-knowledge's size cap are not
//!   read at all.
//! - **Embeddings.** One built-in embedding model, the catalogue's nomic-embed-text v2 MoE
//!   (#201, #1667), downloaded on the first-launch "Getting ready" screen or from the project's
//!   Files card. Chunks are embedded in batches, outside the database lock, with nomic's task
//!   prefixes. Vectors of different models are never compared: a different model id re-embeds
//!   the stored chunks (no file is read again). Without the model a project's files are **not
//!   searched** (no keyword stand-in), and the sources under each answer say so and offer the
//!   download.
//! - **Retrieval.** For a chat in a project, the question's best excerpts go into the system
//!   prompt as quoted, cited, untrusted data (items the assembler renders), and what the
//!   answer was given is recorded ([`dn_knowledge::record_sources`]) for the UI.
//! - **Past chats** (#346): each live chat that isn't incognito is a source `chat:<id>` for
//!   `search_chats` ([`dn_memory::chats`]), kept in step at start and when a turn ends
//!   ([`chat_changed`]); a deleted or incognito chat leaves it.
//! - **Delete all** removes the index with the rest (`state.rs`).

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_core::Id;
use dn_knowledge::{EmbedKind, Embedder, Index, QueryVector, SearchMode, SourceFile, Sources};
use dn_store::Connection;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, mpsc};

type AppStateRef<'a> = tauri::State<'a, Arc<AppState>>;

/// The one embedding model project search uses: nomic-embed-text v2 MoE at Q5_K_M (#201; chosen
/// by the evaluation in #128 and #194), pinned by size and SHA-256 in the catalogue.
pub const DEFAULT_EMBED_MODEL: &str = "nomic-embed-text-v2-moe-q5_k_m";
/// Excerpts given to the model per question.
const TOP_K: usize = 6;
/// Chunks embedded per call to the model.
const EMBED_BATCH: usize = 16;

enum Job {
    /// Everything: projects that are gone, conversations that are gone, every live project.
    Reconcile,
    Project(Id),
    /// A chat changed (a turn ended, it was renamed or deleted): bring its `chat:<id>` source
    /// in step.
    Chat(Id),
    /// Embed whatever isn't embedded by the current model yet (it was just downloaded or
    /// changed), from the stored chunks: no file is read again.
    EmbedAll,
}

static WORKER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

/// By project: the names of files left out of the search index because they hold a key, a
/// token or a password (#1244). Set each time the project is indexed; not stored.
static HELD_BACK: OnceLock<Mutex<HashMap<Id, Vec<String>>>> = OnceLock::new();

fn held_back() -> &'static Mutex<HashMap<Id, Vec<String>>> {
    HELD_BACK.get_or_init(Mutex::default)
}

/// Whether `content` is text that holds a key, a token or a password. A file that isn't
/// text is left to the index's own rules.
fn holds_secret(content: &[u8]) -> bool {
    std::str::from_utf8(content).is_ok_and(|t| {
        dn_tools::redact::holds_secret(&serde_json::Value::String(t.to_owned()), false)
    })
}

/// Starts the index worker (once) and queues a full reconcile. Called after the app state is
/// open (Projects has purged what was deleted).
pub fn start(state: &Arc<AppState>) {
    let (tx, rx) = mpsc::channel();
    if WORKER.set(tx.clone()).is_err() {
        return;
    }
    let _ = tx.send(Job::Reconcile);
    let st = Arc::clone(state);
    let spawned = std::thread::Builder::new()
        .name("knowledge-index".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                // Coalesce what queued up meanwhile: one reconcile covers every project.
                let mut reconcile = false;
                let mut projects = Vec::new();
                let mut chats = Vec::new();
                let mut take = |job: Job| match job {
                    Job::Reconcile => reconcile = true,
                    Job::Project(p) if !projects.contains(&p) => projects.push(p),
                    Job::Chat(c) if !chats.contains(&c) => chats.push(c),
                    Job::Project(_) | Job::Chat(_) | Job::EmbedAll => {}
                };
                take(first);
                while let Ok(more) = rx.try_recv() {
                    take(more);
                }
                let result = if reconcile {
                    reconcile_all(&st)
                } else {
                    projects
                        .iter()
                        .try_for_each(|p| index_project(&st, *p))
                        .and_then(|()| chats.iter().try_for_each(|c| index_chat(&st, *c)))
                        .and_then(|()| embed_pending(&st, None))
                };
                if let Err(e) = result {
                    tracing::warn!("knowledge index: {e}");
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("knowledge index: could not start ({e}); project files won't be searched");
    }
}

/// The search model has just become ready: embed what was indexed without it, in the
/// background (otherwise the backlog waits for the next change or for a status check).
pub fn model_ready() {
    if let Some(tx) = WORKER.get() {
        let _ = tx.send(Job::EmbedAll);
    }
}

/// A chat changed (a turn ended, renamed, deleted or restored): bring its entry in the
/// past-chats index in step, in the background (#346).
pub fn chat_changed(conversation_id: Id) {
    if let Some(tx) = WORKER.get() {
        let _ = tx.send(Job::Chat(conversation_id));
    }
}

/// A chat message that holds a key, token or password stays out of the index and out of
/// the sidebar's message results (#1244).
pub(crate) fn message_holds_secret(text: &str) -> bool {
    dn_tools::redact::holds_secret(&serde_json::Value::String(text.to_owned()), false)
}

/// One chat's `chat:<id>` source: indexed while it's live and not incognito, removed otherwise.
fn index_chat(state: &AppState, conversation_id: Id) -> Result<(), String> {
    let db = state.db().map_err(|e| e.message)?;
    dn_memory::chats::index_chat(&db, conversation_id, None, &message_holds_secret).map_err(err)
}

/// A project's files changed (added, removed, restored; the project deleted or restored):
/// re-index it in the background.
pub fn files_changed(project_id: Id) {
    if let Some(tx) = WORKER.get() {
        let _ = tx.send(Job::Project(project_id));
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Brings one project's index in step with its live files. A deleted project has no live
/// files, so its index goes.
pub fn index_project(state: &AppState, project_id: Id) -> Result<(), String> {
    let files = {
        let db = state.db().map_err(|e| e.message)?;
        dn_store::project::list_files(&db, project_id).map_err(err)?
    };
    let (sources, held) = read_files(state, &files);
    let db = state.db().map_err(|e| e.message)?;
    let report = Index::new(&db)
        .sync_source(&project_id.to_string(), &sources, None)
        .map_err(err)?;
    // Only once the index holds what the list says. The map holds plain names: a panic
    // elsewhere doesn't make it wrong.
    let mut m = held_back().lock().unwrap_or_else(|p| p.into_inner());
    if held.is_empty() {
        m.remove(&project_id);
    } else {
        m.insert(project_id, held);
    }
    drop(m);
    if !report.skipped.is_empty() {
        tracing::info!(
            "knowledge index: {} file(s) of a project are not searchable (not text, or empty)",
            report.skipped.len()
        );
    }
    Ok(())
}

/// The local copies of `files` as dn-knowledge inputs. Too-large files are not read; a copy
/// that can't be read is left out (and so dropped from the index).
fn read_files(
    state: &AppState,
    files: &[dn_store::project::ProjectFile],
) -> (Vec<SourceFile>, Vec<String>) {
    let Some(root) = state.project_files_root() else {
        return (Vec::new(), Vec::new());
    };
    let read = files
        .iter()
        .filter(|f| f.size <= dn_knowledge::chunk::MAX_FILE_BYTES as u64)
        .filter_map(|f| {
            let path = dn_store::project::file_path(root, f);
            match std::fs::read(&path) {
                Ok(content) => Some((f, content)),
                Err(e) => {
                    tracing::warn!("knowledge index: a project file's copy can't be read: {e}");
                    None
                }
            }
        });
    screen(read)
}

/// Splits files into what is indexed and the names of those left out whole because they hold
/// a key, a token or a password: not masked, as masking would change what a search finds.
fn screen<'a>(
    files: impl IntoIterator<Item = (&'a dn_store::project::ProjectFile, Vec<u8>)>,
) -> (Vec<SourceFile>, Vec<String>) {
    let (mut sources, mut held) = (Vec::new(), Vec::new());
    for (f, content) in files {
        if holds_secret(&content) {
            held.push(f.name.clone());
        } else {
            sources.push(SourceFile {
                file_id: f.id.to_string(),
                display_path: f.name.clone(),
                content,
            });
        }
    }
    (sources, held)
}

/// Full reconcile: drops the index of projects and the sources of conversations that are
/// gone, re-indexes every live project and every live chat that isn't incognito (a `chat:`
/// source of a chat that's gone or incognito is removed), then embeds what isn't embedded
/// yet.
fn reconcile_all(state: &AppState) -> Result<(), String> {
    let (live, live_chats, stale_conversations) = {
        let db = state.db().map_err(|e| e.message)?;
        let mut live: Vec<Id> = dn_store::project::list_all_files(&db)
            .map_err(err)?
            .into_iter()
            .map(|f| f.project_id)
            .collect();
        live.sort();
        live.dedup();
        let gone = |c: &String| {
            serde_json::from_value::<Id>(serde_json::Value::String(c.clone())).map_or(true, |id| {
                matches!(
                    dn_store::chat::get_conversation(&db, id),
                    Err(dn_store::StoreError::NotFound(_))
                )
            })
        };
        let stale: Vec<String> = dn_knowledge::conversations_with_sources(&db)
            .map_err(err)?
            .into_iter()
            .filter(gone)
            .collect();
        let chats: Vec<Id> = dn_store::chat::list_conversations(&db)
            .map_err(err)?
            .into_iter()
            .filter(|c| !c.incognito)
            .map(|c| c.id)
            .collect();
        (live, chats, stale)
    };
    {
        let db = state.db().map_err(|e| e.message)?;
        let idx = Index::new(&db);
        for s in idx.sources().map_err(err)? {
            let keep = match s.strip_prefix("chat:") {
                // A past chat stays while it's live and not incognito (search_chats, #346).
                Some(_) => live_chats
                    .iter()
                    .any(|c| dn_memory::chats::source_id(*c) == s),
                None => live.iter().any(|p| p.to_string() == s),
            };
            if !keep {
                idx.remove_source(&s).map_err(err)?;
            }
        }
        for c in &stale_conversations {
            dn_knowledge::remove_conversation_sources(&db, c).map_err(err)?;
        }
    }
    for p in live {
        index_project(state, p)?;
    }
    // Unchanged chats are skipped by their hash, so this is cheap after the first start.
    for c in live_chats {
        index_chat(state, c)?;
    }
    embed_pending(state, None)
}

/// Embeds chunks that have no embedding from the current model yet, in batches, without
/// holding the database while the model runs. Nothing to do without an embedding model.
fn embed_pending(state: &AppState, source: Option<&str>) -> Result<(), String> {
    match embedder(state)? {
        Some(emb) => embed_pending_with(state, &emb, source),
        None => Ok(()),
    }
}

/// [`embed_pending`] with a given model (tests use a fake one).
fn embed_pending_with(
    state: &AppState,
    emb: &dyn Embedder,
    source: Option<&str>,
) -> Result<(), String> {
    loop {
        let batch = {
            let db = state.db().map_err(|e| e.message)?;
            Index::new(&db)
                .pending_embeddings(source, emb.model_id(), emb.dimension(), EMBED_BATCH)
                .map_err(err)?
        };
        if batch.is_empty() {
            return Ok(());
        }
        let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
        let vecs = emb.embed(&texts, EmbedKind::Document)?;
        if vecs.len() != batch.len() {
            return Err("the embedding model returned the wrong number of vectors".into());
        }
        let items: Vec<(i64, String, Vec<f32>)> = batch
            .into_iter()
            .zip(vecs)
            .map(|((id, text), v)| (id, text, v))
            .collect();
        let db = state.db().map_err(|e| e.message)?;
        Index::new(&db)
            .store_embeddings(emb.model_id(), emb.dimension(), &items)
            .map_err(err)?;
    }
}

/// Task prefixes per embedding model family: (id fragment, document prefix, query prefix).
/// One table, so a model added for #128 (e5: `passage: ` / `query: `, Qwen3-Embedding: an
/// instruction on queries) is one row. Models not listed get none.
const PREFIXES: &[(&str, &str, &str)] =
    &[("nomic-embed-text", "search_document: ", "search_query: ")];

/// The task prefix `model_id` expects for `kind`.
pub fn prefix(model_id: &str, kind: EmbedKind) -> &'static str {
    PREFIXES
        .iter()
        .find(|(fragment, _, _)| model_id.contains(fragment))
        .map_or("", |(_, doc, query)| match kind {
            EmbedKind::Document => doc,
            EmbedKind::Query => query,
        })
}

/// The local embedding model, loaded: its id, its file's SHA-256 (the catalogue's, verified
/// at download; `None` for a model from elsewhere) and vector size, and a blocking `embed`.
pub struct LocalEmbedder {
    model_id: String,
    sha256: Option<String>,
    dimension: usize,
    model: Arc<crate::local::ResidentEmbedding<dn_inference::LlamaCppBackend>>,
}

impl LocalEmbedder {
    /// The SHA-256 of the model's file: the catalogue's, which the download verified the file
    /// against. `None` for a model from elsewhere.
    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }

    fn input(&self, texts: &[String], kind: EmbedKind) -> Vec<String> {
        let p = prefix(&self.model_id, kind);
        texts.iter().map(|t| format!("{p}{t}")).collect()
    }

    /// Embeds `texts` (with the model's task prefix). Blocks; call it off the async workers.
    pub fn embed_now(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
        let input = self.input(texts, kind);
        tauri::async_runtime::block_on(self.model.embed(&input)).map_err(err)
    }

    /// Per text, whether [`Self::embed_now`] reads only its start (it takes more of the
    /// model's tokens, prefix included, than one embedding reads).
    /// Per text: the tokens the model reads from it, and whether that cuts it short.
    pub fn lengths(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<(usize, bool)>, String> {
        self.model
            .backend()
            .embed_lengths(self.model.handle(), &self.input(texts, kind))
            .map_err(err)
    }
}

impl dn_knowledge::Embedder for LocalEmbedder {
    fn model_id(&self) -> &str {
        &self.model_id
    }
    fn dimension(&self) -> usize {
        self.dimension
    }
    fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
        self.embed_now(texts, kind)
    }
}

/// The embedding model to use: the built-in one, once it is downloaded and verified. `None`:
/// it isn't there (project files aren't searched).
fn embed_model_id(state: &AppState) -> Result<Option<String>, String> {
    let Some(local) = state.models.local.as_ref() else {
        return Ok(None);
    };
    Ok(local
        .is_ready(DEFAULT_EMBED_MODEL)
        .then(|| DEFAULT_EMBED_MODEL.to_owned()))
}

/// The embedding model, loaded on first use. `Ok(None)`: it isn't downloaded. A model that is
/// downloaded but fails to load is an error. Blocking.
pub(crate) fn embedder(state: &AppState) -> Result<Option<LocalEmbedder>, String> {
    let Some(id) = embed_model_id(state)? else {
        return Ok(None);
    };
    let local = state.models.local.as_ref().ok_or("no local models")?;
    let (model, sha256) = tauri::async_runtime::block_on(local.embedding_model(&id))
        .map_err(|e| format!("the embedding model couldn't be loaded: {e}"))?;
    // The vector size, from the model itself (it fixes the index's dimension guard).
    let probe = tauri::async_runtime::block_on(model.embed(&["dimension probe".to_owned()]))
        .map_err(err)?;
    let dimension = probe.first().map_or(0, Vec::len);
    if dimension == 0 {
        return Err("the embedding model returned no vector".into());
    }
    Ok(Some(LocalEmbedder {
        model_id: format!("local:{id}"),
        sha256,
        dimension,
        model,
    }))
}

/// The embedding of `text` as a search query, made with the search model without holding the
/// database. `Ok(None)` with the model not downloaded or an empty text. A model that's there
/// but fails is an error. Blocking.
pub fn query_vector(state: &AppState, text: &str) -> Result<Option<QueryVector>, String> {
    vector_for(embedder(state)?.as_ref(), text)
}

fn vector_for(emb: Option<&LocalEmbedder>, text: &str) -> Result<Option<QueryVector>, String> {
    match emb {
        Some(e) if !text.trim().is_empty() => Ok(Some(QueryVector {
            model_id: e.model_id.clone(),
            values: e
                .embed_now(&[text.to_owned()], EmbedKind::Query)?
                .into_iter()
                .next()
                .ok_or("no vector for the question")?,
        })),
        _ => Ok(None),
    }
}

fn search_failed(e: String) -> IpcError {
    tracing::warn!("knowledge search: {e}");
    IpcError::new("knowledge", "Searching the files failed. Try again.")
}

/// What a project chat's search takes from the embedding model: made by [`prepare_search`]
/// before the turn takes the database, so loading and running the model never happens with it
/// held (#1083). The default (no vector, no model) is for chats outside a project.
#[derive(Default)]
pub struct SearchPrep {
    /// An embedding model took part: the search is "hybrid", not "keyword".
    hybrid: bool,
    vector: Option<QueryVector>,
    /// The chat is in a project.
    in_project: bool,
}

impl SearchPrep {
    /// The chat is in a project and the search model wasn't used: the project's files are not
    /// searched, by keywords or otherwise (#1667). The documents attached to the chat still are.
    fn project_unsearched(&self) -> bool {
        self.in_project && !self.hybrid
    }
}

/// Loads the embedding model (when the chat is in a project and it is downloaded) and embeds
/// `question`, which is the chat's last user message when `None`. Takes the database only to
/// read the chat, and lets go of it before the model runs. Blocking.
pub fn prepare_search(
    state: &AppState,
    conversation_id: Id,
    question: Option<&str>,
) -> IpcResult<SearchPrep> {
    let (in_project, last_user) = {
        let db = state.db()?;
        let in_project = dn_store::chat::get_conversation(&db, conversation_id)?
            .project_id
            .is_some();
        let last_user = match question {
            Some(_) => None,
            None if in_project => dn_store::chat::list_messages(&db, conversation_id)?
                .iter()
                .rev()
                .find(|m| m.role == dn_core::chat::Role::User)
                .map(|m| m.text()),
            None => None,
        };
        (in_project, last_user)
    };
    if !in_project {
        return Ok(SearchPrep::default());
    }
    let question = question
        .map(str::to_owned)
        .or(last_user)
        .unwrap_or_default();
    let emb = embedder(state).map_err(search_failed)?;
    let vector = vector_for(emb.as_ref(), &question).map_err(search_failed)?;
    Ok(SearchPrep {
        hybrid: emb.is_some(),
        vector,
        in_project: true,
    })
}

/// Documents shorter than this (all of the chat's together, in characters) are given whole;
/// longer ones, only the passages that match the question. The same size as the excerpts a
/// project question gets ([`dn_knowledge::MAX_CONTEXT_CHARS`]).
const WHOLE_DOCUMENTS_CHARS: usize = dn_knowledge::MAX_CONTEXT_CHARS;
/// The source the chat's documents are searched as, in a throwaway index.
const CHAT_DOCUMENTS: &str = "chat-documents";

/// The passages of the chat's attached documents for `question`, best first: all of them in
/// order when the documents are short, else the best matches by keyword (a throwaway
/// in-memory index, so nothing is stored and nothing goes stale). A question that matches
/// little gets the openings of the documents to make up [`TOP_K`], so "summarise this" still
/// gets something to read.
fn document_hits(
    docs: &[crate::chat_files::DocumentText],
    question: &str,
) -> IpcResult<Vec<dn_knowledge::Hit>> {
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    let hit =
        |next: &mut i64, d: &crate::chat_files::DocumentText, c: dn_knowledge::chunk::Chunk| {
            *next -= 1;
            dn_knowledge::Hit {
                chunk_id: *next,
                source_id: CHAT_DOCUMENTS.into(),
                file_id: d.file_id.to_string(),
                display_path: d.name.clone(),
                start_line: c.start_line,
                end_line: c.end_line,
                text: c.text,
                score: 0.0,
                origins: dn_core::origin::Origins::new(),
            }
        };
    let mut next = 0i64;
    let total: usize = docs.iter().map(|d| d.text.chars().count()).sum();
    if total <= WHOLE_DOCUMENTS_CHARS {
        // One excerpt for each document, whole: chunks overlap, so their sizes would add up
        // to more than the documents' and the budget would cut the last ones off unseen.
        return Ok(docs
            .iter()
            .map(|d| {
                let lines = u32::try_from(d.text.lines().count()).unwrap_or(u32::MAX);
                let whole = dn_knowledge::chunk::Chunk {
                    start_line: 1,
                    end_line: lines.max(1),
                    text: d.text.clone(),
                };
                hit(&mut next, d, whole)
            })
            .collect());
    }
    let conn = Connection::open_in_memory().map_err(|e| search_failed(e.to_string()))?;
    for m in dn_knowledge::migrations() {
        conn.execute_batch(m)
            .map_err(|e| search_failed(e.to_string()))?;
    }
    let index = Index::new(&conn);
    let files: Vec<SourceFile> = docs
        .iter()
        .map(|d| SourceFile {
            file_id: d.file_id.to_string(),
            display_path: d.name.clone(),
            content: d.text.clone().into_bytes(),
        })
        .collect();
    let report = index
        .sync_source(CHAT_DOCUMENTS, &files, None)
        .map_err(|e| search_failed(e.to_string()))?;
    if !report.skipped.is_empty() {
        return Err(search_failed(format!(
            "documents left out of the search: {:?}",
            report.skipped
        )));
    }
    let mut hits = index
        .search_with(&[CHAT_DOCUMENTS], question, TOP_K, None)
        .map_err(|e| search_failed(e.to_string()))?;
    // The openings, until there are TOP_K passages: one document at a time, each from its start.
    let mut depth = 0;
    while hits.len() < TOP_K {
        let mut added = false;
        for d in docs {
            let chunks = dn_knowledge::chunk::chunk(&d.text);
            let Some(c) = chunks.into_iter().nth(depth) else {
                continue;
            };
            let id = d.file_id.to_string();
            if hits.len() < TOP_K
                && !hits
                    .iter()
                    .any(|h| h.file_id == id && h.start_line == c.start_line)
            {
                hits.push(hit(&mut next, d, c));
                added = true;
            }
        }
        depth += 1;
        if !added && depth > TOP_K {
            break;
        }
    }
    Ok(hits)
}

/// Keeps the first `budget` characters of the hits' text, in order: later hits are cut short
/// or dropped.
fn cap_chars(hits: &mut Vec<dn_knowledge::Hit>, budget: usize) {
    let mut left = budget;
    hits.retain_mut(|h| {
        if left == 0 {
            return false;
        }
        if h.text.chars().count() > left {
            h.text = h.text.chars().take(left).collect();
        }
        left -= h.text.chars().count();
        true
    });
}

/// For a chat in a project, or with attached documents: the question's excerpts, as untrusted
/// items for the turn's retrieved slot (ADR-0020 §2), best first, with ids `S1`, `S2`, … that
/// the answer cites. The documents' passages come before the project's. Records what the
/// answer `message_id` was given. Empty for a chat with neither. `prep` comes from
/// [`prepare_search`] and is made before `db` is taken: this never runs a model and never asks
/// the state for the database again. Blocking.
pub fn context_for(
    db: &Connection,
    conversation_id: Id,
    message_id: Id,
    question: &str,
    prep: &SearchPrep,
    documents: &[crate::chat_files::DocumentText],
) -> IpcResult<Vec<dn_runtime::Item>> {
    let project_id = dn_store::chat::get_conversation(db, conversation_id)?.project_id;
    if project_id.is_none() && documents.is_empty() {
        return Ok(Vec::new());
    }
    let mut hits = document_hits(documents, question)?;
    let documents_kept = if let Some(project_id) = project_id.filter(|_| !prep.project_unsearched())
    {
        let query_vector = prep.vector.as_ref();
        let project_hits = Index::new(db)
            .search_with(&[&project_id.to_string()], question, TOP_K, query_vector)
            .map_err(|e| search_failed(e.to_string()))?;
        // The documents come first but leave the project's excerpts half the room.
        if !project_hits.is_empty() {
            cap_chars(&mut hits, WHOLE_DOCUMENTS_CHARS / 2);
        }
        let documents_kept = hits.len();
        hits.extend(project_hits);
        documents_kept
    } else {
        hits.len()
    };
    // The citations, labelled as the items are; the assembler fits the items to the model.
    let (_, mut citations) = dn_knowledge::context_block(&hits);
    for c in citations.iter_mut().take(documents_kept) {
        c.document = true;
    }
    let items = hits
        .iter()
        .zip(&citations)
        .map(|(h, c)| {
            let source = dn_core::untrusted::SourceRef::new(c.label.clone())
                .attr("file", h.display_path.clone());
            // A document's lines are lines of its extracted text, which the person can't find
            // in the file: only a project file's are given.
            dn_runtime::Item {
                source: if c.document {
                    source
                } else {
                    source.attr("lines", format!("{}-{}", h.start_line, h.end_line))
                },
                text: h.text.clone(),
            }
        })
        .collect();
    // What the project's files were searched with; the documents' passages are marked in the
    // citations, so an answer from documents alone doesn't advise a search model.
    let mode = if prep.hybrid {
        SearchMode::Hybrid
    } else {
        SearchMode::Keyword
    };
    dn_knowledge::record_sources(
        db,
        &message_id.to_string(),
        &conversation_id.to_string(),
        &Sources { mode, citations },
    )
    .map_err(|e| search_failed(e.to_string()))?;
    Ok(items)
}

// ---- the search model (#171, #1667): never bundled; downloaded on the first-launch "Getting
// ready" screen, or from a project's Files card when that was skipped.

/// Key of the remembered "skipped" answer in dn-knowledge's prefs (cleared by Delete all).
const SETUP_KEY: &str = "search_model_setup";

#[derive(serde::Serialize, Clone, Debug)]
pub struct SearchModel {
    pub id: String,
    pub name: String,
    /// Download size in bytes (shown as "371 MB").
    pub size: u64,
    pub state: crate::local::DownloadState,
}

impl SearchModel {
    fn of(r: crate::local::LocalModelRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            size: r.size,
            state: r.state,
        }
    }
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmbedProgress {
    pub done: u64,
    pub total: u64,
}

/// What the UI needs for the Getting ready screen, the project's search-model line and the
/// progress of "improving search".
#[derive(serde::Serialize, Clone, Debug)]
pub struct KnowledgeStatus {
    /// The Getting ready screen is due: the model isn't there and "Skip for now" wasn't pressed.
    pub setup: bool,
    /// `None`: no local models in this build (nothing to download).
    pub model: Option<SearchModel>,
    /// While the model is installed and the index isn't fully embedded by it yet.
    pub embedding: Option<EmbedProgress>,
}

/// The search model's state and the progress of embedding. If the model is installed and
/// chunks still wait for it (e.g. it was just downloaded), embedding them is queued here.
pub fn status(state: &AppState) -> Result<KnowledgeStatus, String> {
    let model = state
        .models
        .local
        .as_ref()
        .map(|local| local.rows())
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.id == DEFAULT_EMBED_MODEL)
        .map(SearchModel::of);
    let ready = matches!(
        model.as_ref().map(|m| &m.state),
        Some(crate::local::DownloadState::Ready)
    );
    let skipped = dn_knowledge::get_pref(&*state.db().map_err(|e| e.message)?, SETUP_KEY)
        .map_err(err)?
        .is_some();
    let embedding = if ready {
        let (done, total) = dn_knowledge::embedding_counts(
            &*state.db().map_err(|e| e.message)?,
            &format!("local:{DEFAULT_EMBED_MODEL}"),
        )
        .map_err(err)?;
        (done < total).then(|| {
            if let Some(tx) = WORKER.get() {
                let _ = tx.send(Job::EmbedAll);
            }
            EmbedProgress { done, total }
        })
    } else {
        None
    };
    Ok(KnowledgeStatus {
        setup: model.is_some() && !ready && !skipped,
        model,
        embedding,
    })
}

/// Starts the verified download of the search model (nothing happens when it is there or on its
/// way). Once it is ready, [`status`] queues embedding the existing chunks.
pub fn download_model(state: &AppState) -> Result<(), String> {
    let local = state
        .models
        .local
        .as_ref()
        .ok_or("local models aren't available in this build")?;
    if !local.is_ready(DEFAULT_EMBED_MODEL) {
        local.download(DEFAULT_EMBED_MODEL)?;
    }
    Ok(())
}

/// The files of `project_id` left out of search because they hold a key, a token or a
/// password (#1244): names only.
#[tauri::command]
pub async fn list_unsearchable_files(project_id: Id) -> IpcResult<Vec<String>> {
    let m = held_back().lock().unwrap_or_else(|p| p.into_inner());
    Ok(m.get(&project_id).cloned().unwrap_or_default())
}

/// "Skip for now" on the Getting ready screen: it isn't shown again.
pub fn skip_setup(state: &AppState) -> Result<(), String> {
    dn_knowledge::set_pref(&*state.db().map_err(|e| e.message)?, SETUP_KEY, "skipped").map_err(err)
}

#[tauri::command]
pub async fn knowledge_status(state: AppStateRef<'_>) -> IpcResult<KnowledgeStatus> {
    crate::commands::blocking(&state, |s| {
        status(s).map_err(|e| IpcError::new("knowledge", e))
    })
    .await
}

#[tauri::command]
pub async fn knowledge_download(state: AppStateRef<'_>) -> IpcResult<()> {
    crate::commands::blocking(&state, |s| {
        download_model(s).map_err(|e| IpcError::new("knowledge", e))
    })
    .await
}

#[tauri::command]
pub async fn knowledge_skip_setup(state: AppStateRef<'_>) -> IpcResult<()> {
    crate::commands::blocking(&state, |s| {
        skip_setup(s).map_err(|e| IpcError::new("knowledge", e))
    })
    .await
}

/// The sources shown under an answer: what reached the model, and how many of the
/// documents' passages the model's context had no room for.
#[derive(serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct ShownSources {
    #[serde(flatten)]
    pub sources: Sources,
    pub documents_left_out: usize,
    /// The chat is in a project and its files weren't searched: the search model wasn't there
    /// (no keyword stand-in, #1667). The documents attached to the chat were still read.
    pub project_unsearched: bool,
}

/// What the answer `message_id` was given, or `None` when it was given no excerpts. Excerpts
/// the context assembler left out to fit the model (recorded with the answer's run) are not
/// listed; the documents' ones among them are counted, so the person is told.
pub fn shown_sources(conn: &Connection, message_id: Id) -> IpcResult<Option<ShownSources>> {
    let Some(mut sources) = dn_knowledge::sources_for(conn, &message_id.to_string())
        .map_err(|e| IpcError::new("knowledge", e.to_string()))?
    else {
        return Ok(None);
    };
    let left_out: Vec<String> = crate::runs::for_message(conn, message_id)?
        .map(|r| {
            r.dropped
                .into_iter()
                .filter(|d| d.slot == dn_core::run::Slot::Retrieved)
                .map(|d| d.source)
                .collect()
        })
        .unwrap_or_default();
    let documents_left_out = sources
        .citations
        .iter()
        .filter(|c| c.document && left_out.contains(&c.label))
        .count();
    sources.citations.retain(|c| !left_out.contains(&c.label));
    // In a project chat the project's files are searched with the model or not at all, so an
    // answer recorded as keyword-only there means they weren't searched.
    let in_project = dn_store::chat::get_message(conn, message_id)
        .and_then(|m| dn_store::chat::get_conversation(conn, m.conversation_id))
        .map(|c| c.project_id.is_some())
        .unwrap_or(false);
    let project_unsearched = in_project && sources.mode == SearchMode::Keyword;
    Ok(Some(ShownSources {
        sources,
        documents_left_out,
        project_unsearched,
    }))
}

/// [`shown_sources`] for the sources under an answer.
#[tauri::command]
pub async fn message_sources(
    state: AppStateRef<'_>,
    message_id: Id,
) -> IpcResult<Option<ShownSources>> {
    crate::commands::blocking(&state, move |s| shown_sources(&*s.db()?, message_id)).await
}

#[cfg(test)]
mod tests {
    /// A secret built at run time, so none sits in the source.
    fn canary() -> String {
        format!(
            "{}_{}",
            "ghp",
            "a1B2c3D4e5F6g7H8i9J0".repeat(2).get(..36).unwrap()
        )
    }

    fn pfile(name: &str) -> dn_store::project::ProjectFile {
        dn_store::project::ProjectFile {
            id: Id::new(),
            project_id: Id::new(),
            name: name.into(),
            media_type: "text/plain".into(),
            size: 10,
            sha256: String::new(),
            source_path: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn a_secret_file_is_held_back_by_name_and_the_others_are_indexed() {
        let (keys, notes) = (pfile("keys.txt"), pfile("notes.txt"));
        let (sources, held) = super::screen([
            (&keys, format!("export TOKEN={}\n", canary()).into_bytes()),
            (&notes, b"Notes about March.\n".to_vec()),
        ]);
        assert_eq!(held, vec!["keys.txt".to_owned()]);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].display_path, "notes.txt");
    }

    #[test]
    fn a_file_with_a_secret_is_left_out_of_the_index_and_plain_text_is_not() {
        assert!(super::holds_secret(
            format!("deploy with {}\n", canary()).as_bytes()
        ));
        // Ordinary code and prose about tokens and passwords stays searchable.
        assert!(!super::holds_secret(
            b"token: string\nmax_tokens: 1000\nPassword: required\n"
        ));
        // A large plain file is not "too big to check".
        assert!(!super::holds_secret(
            "a plain line of notes\n".repeat(8000).as_bytes()
        ));
        assert!(!super::holds_secret(b"Notes about the weather in March.\n"));
        assert!(
            !super::holds_secret(&[0xff, 0xfe, 0x00]),
            "not text: the index's own rules"
        );
    }

    use super::*;

    /// A deterministic stand-in for the embedding model.
    struct Fake(&'static str);
    impl Embedder for Fake {
        fn model_id(&self) -> &str {
            self.0
        }
        fn dimension(&self) -> usize {
            4
        }
        fn embed(&self, texts: &[String], _: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
            Ok(texts.iter().map(|_| vec![0.5; 4]).collect())
        }
    }

    #[test]
    fn a_full_reconcile_keeps_live_chats_in_the_chat_search_and_drops_deleted_ones() {
        use dn_store::chat::{self as store, NewMessage};
        let st = AppState::in_memory().unwrap();
        let (live, gone, secret) = {
            let db = st.db().unwrap();
            let mk = |title: &str, incognito: bool| {
                let c = store::create_conversation_with(&db, title, None, incognito).unwrap();
                store::add_message(&db, c.id, NewMessage::user_text("dentist in Lisbon")).unwrap();
                c.id
            };
            let (live, gone, secret) = (mk("live", false), mk("gone", false), mk("secret", true));
            for c in [live, gone, secret] {
                dn_memory::chats::index_chat(&db, c, None, &|_| false).unwrap();
            }
            store::delete_conversation(&db, gone).unwrap();
            (live, gone, secret)
        };
        reconcile_all(&st).unwrap();
        let db = st.db().unwrap();
        let found = |c: Id| {
            let src = dn_memory::chats::source_id(c);
            !Index::new(&db)
                .search(&[src.as_str()], "dentist", 5, None)
                .unwrap()
                .is_empty()
        };
        assert!(found(live), "a live chat's entry survives the reconcile");
        assert!(!found(gone), "a deleted chat's entry goes");
        assert!(!found(secret), "an incognito chat is never there");
    }

    #[test]
    fn a_model_added_later_embeds_the_stored_chunks_without_reading_files_and_a_new_model_re_embeds()
     {
        // No project-files folder at all: embedding can't read a file even if it tried.
        let st = AppState::in_memory().unwrap();
        assert!(st.project_files_root().is_none());
        {
            let db = st.db().unwrap();
            Index::new(&db)
                .sync_source(
                    "p",
                    &[SourceFile {
                        file_id: "f".into(),
                        display_path: "plan.md".into(),
                        content: b"The launch is in May.".to_vec(),
                    }],
                    None,
                )
                .unwrap();
        }
        let counts = |m: &str| dn_knowledge::embedding_counts(&st.db().unwrap(), m).unwrap();
        assert_eq!(counts("local:a"), (0, 1));
        embed_pending_with(&st, &Fake("local:a"), None).unwrap();
        assert_eq!(counts("local:a"), (1, 1));
        embed_pending_with(&st, &Fake("local:b"), None).unwrap();
        assert_eq!(
            counts("local:b"),
            (1, 1),
            "another model re-embeds by model id"
        );
        assert_eq!(counts("local:a"), (0, 1));
    }

    #[test]
    fn nomic_gets_its_task_prefixes_and_other_models_none() {
        let id = format!("local:{DEFAULT_EMBED_MODEL}");
        assert_eq!(prefix(&id, EmbedKind::Document), "search_document: ");
        assert_eq!(prefix(&id, EmbedKind::Query), "search_query: ");
        assert_eq!(prefix("local:bge-small", EmbedKind::Query), "");
    }

    #[test]
    fn the_built_in_model_is_nomic_v2_q5_k_m_pinned_in_the_catalogue() {
        let c = dn_models::Catalog::builtin();
        let m = c.get(DEFAULT_EMBED_MODEL).expect("in the catalogue");
        assert_eq!(m.capabilities, [dn_core::model::Capability::Embedding]);
        assert_eq!(m.quant, "Q5_K_M");
        assert_eq!(m.size, 370_828_256);
        assert_eq!(
            m.sha256,
            "a6546bdf4e46288c93d79e6292bbdd8efa7ca87c242a8e60afa9cbacdc641471"
        );
        assert_eq!(m.license, "apache-2.0");
        assert_eq!(
            m.url(),
            "https://huggingface.co/nomic-ai/nomic-embed-text-v2-moe-GGUF/resolve/ffbcf4c99e5d617dda10ec8c0e9f75754b0cbb80/nomic-embed-text-v2-moe.Q5_K_M.gguf"
        );
    }

    /// A models folder where the given catalogue models are downloaded and verified (sparse
    /// files of the catalogue size, with the checksum marker).
    fn with_downloaded(st: &mut AppState, dir: &std::path::Path, ids: &[&str]) {
        let catalog = dn_models::Catalog::builtin();
        std::fs::create_dir_all(dir).unwrap();
        for id in ids {
            let e = catalog.get(id).unwrap();
            let f = std::fs::File::create(dir.join(&e.file)).unwrap();
            f.set_len(e.size).unwrap();
            std::fs::write(dir.join(format!("{}.sha256", e.file)), &e.sha256).unwrap();
        }
        st.models.local = Some(Arc::new(crate::local::LocalModels::new(
            dir.to_path_buf(),
            catalog,
            dn_models::Machine::cpu_only(16 << 30),
        )));
    }

    #[test]
    fn the_getting_ready_screen_is_due_until_the_model_is_there_or_skipped() {
        let dir = std::env::temp_dir().join(format!("dn-knowledge-setup-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        // A build with no local models has nothing to download: no screen.
        assert!(!status(&st).unwrap().setup);
        with_downloaded(&mut st, &dir, &[]);
        let s = status(&st).unwrap();
        assert!(s.setup);
        let m = s.model.unwrap();
        assert_eq!(m.id, DEFAULT_EMBED_MODEL);
        assert_eq!(m.size, 370_828_256);
        assert_eq!(m.state, crate::local::DownloadState::NotDownloaded);
        // Skip for now: not shown again, and the model is still not there.
        skip_setup(&st).unwrap();
        let s = status(&st).unwrap();
        assert!(!s.setup);
        assert_eq!(
            s.model.unwrap().state,
            crate::local::DownloadState::NotDownloaded
        );
        assert_eq!(embed_model_id(&st).unwrap(), None);
        // The model there (downloaded from the project's line, or already in the folder): ready.
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        let s = status(&st).unwrap();
        assert!(!s.setup);
        assert_eq!(s.model.unwrap().state, crate::local::DownloadState::Ready);
        let _ = std::fs::remove_dir_all(&dir);
        // Not skipped, and the model already there (a folder that has it): no screen either.
        let dir = std::env::temp_dir().join(format!("dn-knowledge-setup-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        assert!(!status(&st).unwrap().setup);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Search uses the built-in model and no other: another downloaded embedding model is not
    /// a stand-in, and no slot chooses.
    #[test]
    fn search_uses_the_built_in_model_and_no_other() {
        let q8 = "nomic-embed-text-v2-moe-q8_0";
        let dir = std::env::temp_dir().join(format!("dn-knowledge-only-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        with_downloaded(&mut st, &dir, &[q8]);
        assert_eq!(embed_model_id(&st).unwrap(), None);
        with_downloaded(&mut st, &dir, &[q8, DEFAULT_EMBED_MODEL]);
        assert_eq!(
            embed_model_id(&st).unwrap().as_deref(),
            Some(DEFAULT_EMBED_MODEL)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Skip for now", then the model arrives later (from the project's Files card, or a Hub
    /// download): the chunks indexed meanwhile are embedded, and the screen stays away.
    #[test]
    fn a_download_after_skip_embeds_what_was_indexed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("dn-knowledge-skip-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        with_downloaded(&mut st, &dir, &[]);
        skip_setup(&st).unwrap();
        {
            let db = st.db().unwrap();
            Index::new(&db)
                .sync_source(
                    "p",
                    &[SourceFile {
                        file_id: "f".into(),
                        display_path: "plan.md".into(),
                        content: b"Der Start ist im Mai.".to_vec(),
                    }],
                    None,
                )
                .unwrap();
        }
        let s = status(&st).unwrap();
        assert!(
            !s.setup && s.embedding.is_none(),
            "nothing to embed with yet"
        );
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        let s = status(&st).unwrap();
        assert!(!s.setup);
        assert_eq!(s.embedding, Some(EmbedProgress { done: 0, total: 1 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After the download the stored chunks are embedded with the model (no project-files
    /// folder exists, so no file can be read), and nothing is left to embed after.
    #[test]
    fn a_download_queues_embedding_the_stored_chunks() {
        let dir = std::env::temp_dir().join(format!("dn-knowledge-v2-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        let v2 = format!("local:{DEFAULT_EMBED_MODEL}");
        {
            let db = st.db().unwrap();
            Index::new(&db)
                .sync_source(
                    "p",
                    &[SourceFile {
                        file_id: "f".into(),
                        display_path: "plan.md".into(),
                        content: b"Der Start ist im Mai.".to_vec(),
                    }],
                    None,
                )
                .unwrap();
        }
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        assert!(st.project_files_root().is_none());
        let s = status(&st).unwrap();
        assert_eq!(s.embedding, Some(EmbedProgress { done: 0, total: 1 }));
        embed_pending_with(&st, &Fake("local:nomic-embed-text-v2-moe-q5_k_m"), None).unwrap();
        assert_eq!(
            dn_knowledge::embedding_counts(&st.db().unwrap(), &v2).unwrap(),
            (1, 1)
        );
        assert!(status(&st).unwrap().embedding.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing the search model keeps what was already embedded: after the same model is
    /// downloaded again only what was indexed meanwhile is embedded, and nothing is rebuilt.
    #[test]
    fn indexes_stay_valid_while_the_search_model_is_missing_and_after_it_is_back() {
        let dir = std::env::temp_dir().join(format!("dn-knowledge-gone-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        let v2 = format!("local:{DEFAULT_EMBED_MODEL}");
        let sync = |st: &AppState, name: &str, text: &str| {
            let db = st.db().unwrap();
            let files: Vec<SourceFile> = [
                ("a", "plan.md", "Der Start ist im Mai."),
                (name, name, text),
            ]
            .iter()
            .filter(|(id, _, _)| *id == "a" || !name.is_empty())
            .map(|(id, path, t)| SourceFile {
                file_id: (*id).into(),
                display_path: (*path).into(),
                content: t.as_bytes().to_vec(),
            })
            .collect();
            Index::new(&db).sync_source("p", &files, None).unwrap();
        };
        sync(&st, "", "");
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        embed_pending_with(&st, &Fake("local:nomic-embed-text-v2-moe-q5_k_m"), None).unwrap();
        let counts =
            |st: &AppState| dn_knowledge::embedding_counts(&st.db().unwrap(), &v2).unwrap();
        assert_eq!(counts(&st), (1, 1));
        // The model is removed: the stored embeddings stay, and a file added meanwhile is indexed
        // without one.
        let _ = std::fs::remove_dir_all(&dir);
        with_downloaded(&mut st, &dir, &[]);
        assert!(embed_model_id(&st).unwrap().is_none());
        sync(&st, "b.md", "Das Ende ist im Juli.");
        assert_eq!(counts(&st), (1, 2));
        // The same model is back: only the new chunk waits; the first stays embedded.
        with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
        assert_eq!(
            status(&st).unwrap().embedding,
            Some(EmbedProgress { done: 1, total: 2 })
        );
        embed_pending_with(&st, &Fake("local:nomic-embed-text-v2-moe-q5_k_m"), None).unwrap();
        assert_eq!(counts(&st), (2, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_chat_without_the_search_model_searches_no_project_file() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let p = dn_store::project::create_project(&db, "Thesis").unwrap();
        let conv = dn_store::chat::create_conversation_in(&db, "New chat", Some(p.id)).unwrap();
        Index::new(&db)
            .sync_source(
                &p.id.to_string(),
                &[SourceFile {
                    file_id: "f".into(),
                    display_path: "plan.md".into(),
                    content: b"The launch is on the 14th of May.".to_vec(),
                }],
                None,
            )
            .unwrap();
        // What `prepare_search` makes for a project chat when the model isn't downloaded.
        let prep = SearchPrep {
            in_project: true,
            ..SearchPrep::default()
        };
        let msg = Id::new();
        let items = context_for(&db, conv.id, msg, "when is the launch?", &prep, &[]).unwrap();
        assert!(
            items.is_empty(),
            "no keyword stand-in for the project's files"
        );
        // A document attached to the chat is still read, as for any chat.
        let d = doc("memo.pdf", "The launch is on the 14th of May.".into());
        let answer = dn_store::chat::add_message(
            &db,
            conv.id,
            dn_store::chat::NewMessage::user_text("launch"),
        )
        .unwrap();
        let items = context_for(&db, conv.id, answer.id, "launch", &prep, &[d]).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].text.contains("14th of May"));
        // The sources under that answer say the project's files weren't searched, though a
        // document was read (a chat outside a project never says it).
        let shown = shown_sources(&db, answer.id).unwrap().unwrap();
        assert!(shown.project_unsearched);
        let loose = dn_store::chat::create_conversation_in(&db, "Loose", None).unwrap();
        let other = dn_store::chat::add_message(
            &db,
            loose.id,
            dn_store::chat::NewMessage::user_text("launch"),
        )
        .unwrap();
        let d = doc("memo.pdf", "The launch is on the 14th of May.".into());
        context_for(
            &db,
            loose.id,
            other.id,
            "launch",
            &SearchPrep::default(),
            &[d],
        )
        .unwrap();
        assert!(
            !shown_sources(&db, other.id)
                .unwrap()
                .unwrap()
                .project_unsearched
        );
    }

    #[test]
    fn a_search_without_a_vector_matches_keywords_and_is_recorded_as_keyword() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let p = dn_store::project::create_project(&db, "Thesis").unwrap();
        let conv = dn_store::chat::create_conversation_in(&db, "New chat", Some(p.id)).unwrap();
        Index::new(&db)
            .sync_source(
                &p.id.to_string(),
                &[SourceFile {
                    file_id: "f".into(),
                    display_path: "plan.md".into(),
                    content: b"The launch is on the 14th of May.".to_vec(),
                }],
                None,
            )
            .unwrap();
        let msg = Id::new();
        let items = context_for(
            &db,
            conv.id,
            msg,
            "when is the launch?",
            &SearchPrep::default(),
            &[],
        )
        .unwrap();
        assert_eq!(items.len(), 1, "a project chat gets excerpts");
        assert_eq!(items[0].source.id, "S1");
        assert!(
            items[0]
                .source
                .attrs
                .contains(&("file".into(), "plan.md".into()))
        );
        assert!(items[0].text.contains("14th of May"));
        let s = dn_knowledge::sources_for(&db, &msg.to_string())
            .unwrap()
            .unwrap();
        assert_eq!(s.mode, SearchMode::Keyword);
        assert_eq!(s.citations[0].display_path, "plan.md");
        // A chat outside a project gets nothing, and nothing is recorded.
        let other = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        let m2 = Id::new();
        assert!(
            context_for(
                &db,
                other.id,
                m2,
                "when is the launch?",
                &SearchPrep::default(),
                &[]
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            dn_knowledge::sources_for(&db, &m2.to_string())
                .unwrap()
                .is_none()
        );
    }

    fn doc(name: &str, text: String) -> crate::chat_files::DocumentText {
        crate::chat_files::DocumentText {
            file_id: Id::new(),
            name: name.into(),
            text,
        }
    }

    /// `n` lines of filler, with `needle` as line `at`.
    fn long_text(n: usize, at: usize, needle: &str) -> String {
        (1..=n)
            .map(|i| {
                if i == at {
                    needle.to_string()
                } else {
                    format!("Filler sentence number {i} says nothing of interest here.")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_short_document_is_given_whole_in_a_chat_with_no_project() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        let d = doc(
            "plan.pdf",
            "[page 1]\nThe launch is on the 14th of May.".into(),
        );
        let msg = Id::new();
        let items = context_for(
            &db,
            conv.id,
            msg,
            "summarise this",
            &SearchPrep::default(),
            &[d],
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source.id, "S1");
        assert!(
            items[0]
                .source
                .attrs
                .contains(&("file".into(), "plan.pdf".into()))
        );
        assert!(items[0].text.contains("14th of May"));
        // What the answer was given is recorded for the sources under it.
        let s = dn_knowledge::sources_for(&db, &msg.to_string())
            .unwrap()
            .unwrap();
        assert_eq!(s.mode, SearchMode::Keyword);
        assert_eq!(s.citations[0].display_path, "plan.pdf");
    }

    #[test]
    fn a_document_just_under_the_limit_is_given_to_its_last_line() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        // Many short lines: chunks overlap, so their sizes add up to more than the text's.
        let text: String = (1..=1600).map(|i| format!("l{i}\n")).collect();
        assert!(text.chars().count() <= WHOLE_DOCUMENTS_CHARS);
        let items = context_for(
            &db,
            conv.id,
            Id::new(),
            "summarise",
            &SearchPrep::default(),
            &[doc("list.pdf", text)],
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].text.contains("l1600"), "the last line is there");
    }

    #[test]
    fn documents_leave_the_projects_excerpts_half_the_room_and_are_marked_in_the_sources() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let p = dn_store::project::create_project(&db, "Thesis").unwrap();
        let conv = dn_store::chat::create_conversation_in(&db, "New chat", Some(p.id)).unwrap();
        Index::new(&db)
            .sync_source(
                &p.id.to_string(),
                &[SourceFile {
                    file_id: "f".into(),
                    display_path: "plan.md".into(),
                    content: b"The launch is on the 14th of May.".to_vec(),
                }],
                None,
            )
            .unwrap();
        // A document that would fill the whole budget by itself.
        let text: String = (1..=400)
            .map(|i| format!("line {i} of the launch memo\n"))
            .collect();
        assert!(text.chars().count() <= WHOLE_DOCUMENTS_CHARS);
        let msg = Id::new();
        let items = context_for(
            &db,
            conv.id,
            msg,
            "when is the launch?",
            &SearchPrep::default(),
            &[doc("memo.pdf", text)],
        )
        .unwrap();
        let from_doc: usize = items
            .iter()
            .filter(|i| i.source.attrs.contains(&("file".into(), "memo.pdf".into())))
            .map(|i| i.text.chars().count())
            .sum();
        assert!(from_doc <= WHOLE_DOCUMENTS_CHARS / 2, "{from_doc}");
        assert!(
            items.iter().any(|i| i.text.contains("14th of May")),
            "the project's excerpt is still there"
        );
        let s = dn_knowledge::sources_for(&db, &msg.to_string())
            .unwrap()
            .unwrap();
        let marks: Vec<(&str, bool)> = s
            .citations
            .iter()
            .map(|c| (c.display_path.as_str(), c.document))
            .collect();
        assert_eq!(marks, vec![("memo.pdf", true), ("plan.md", false)]);
    }

    #[test]
    fn a_long_document_gives_the_passages_that_match_the_question() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        let d = doc(
            "report.pdf",
            long_text(
                2000,
                1400,
                "The warranty period is twenty-four months from delivery.",
            ),
        );
        let items = context_for(
            &db,
            conv.id,
            Id::new(),
            "how long is the warranty period?",
            &SearchPrep::default(),
            &[d],
        )
        .unwrap();
        assert_eq!(items.len(), TOP_K);
        assert!(
            items[0].text.contains("twenty-four months"),
            "best match first"
        );
        // The rest make up the number from the opening of the document.
        assert!(items[1..].iter().any(|i| i.text.contains("number 1 says")));
    }

    #[test]
    fn a_question_that_matches_nothing_still_gets_the_start_of_each_document() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        let (a, b) = (
            doc("a.pdf", long_text(1500, 0, "")),
            doc("b.docx", long_text(1500, 0, "")),
        );
        let items = context_for(
            &db,
            conv.id,
            Id::new(),
            "zzzz qqqq",
            &SearchPrep::default(),
            &[a, b],
        )
        .unwrap();
        assert_eq!(items.len(), TOP_K);
        let files: Vec<&str> = items
            .iter()
            .map(|i| {
                i.source
                    .attrs
                    .iter()
                    .find(|(k, _)| k == "file")
                    .unwrap()
                    .1
                    .as_str()
            })
            .collect();
        assert!(
            files.contains(&"a.pdf") && files.contains(&"b.docx"),
            "{files:?}"
        );
    }

    #[test]
    fn documents_come_before_the_projects_excerpts_and_a_chat_with_neither_gets_nothing() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let p = dn_store::project::create_project(&db, "Thesis").unwrap();
        let conv = dn_store::chat::create_conversation_in(&db, "New chat", Some(p.id)).unwrap();
        Index::new(&db)
            .sync_source(
                &p.id.to_string(),
                &[SourceFile {
                    file_id: "f".into(),
                    display_path: "plan.md".into(),
                    content: b"The launch is on the 14th of May.".to_vec(),
                }],
                None,
            )
            .unwrap();
        let d = doc(
            "memo.docx",
            "The launch budget is forty thousand euros.".into(),
        );
        let items = context_for(
            &db,
            conv.id,
            Id::new(),
            "when is the launch?",
            &SearchPrep::default(),
            &[d],
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert!(
            items[0]
                .source
                .attrs
                .contains(&("file".into(), "memo.docx".into()))
        );
        assert!(
            items[1]
                .source
                .attrs
                .contains(&("file".into(), "plan.md".into()))
        );
        let none = dn_store::chat::create_conversation(&db, "New chat").unwrap();
        assert!(
            context_for(&db, none.id, Id::new(), "x", &SearchPrep::default(), &[])
                .unwrap()
                .is_empty()
        );
    }
}

//! Knowledge search over a project's files (#116, dn-knowledge, ADR-0007).
//!
//! - **Index.** A background worker keeps dn-knowledge in step with Projects: a full reconcile
//!   at start, then the projects [`files_changed`] names. It reads only the app's local copies
//!   (`<data dir>/project-files`, through [`dn_store::project::file_path`]); files are
//!   immutable, so a file id identifies its bytes. Files over dn-knowledge's size cap are not
//!   read at all.
//! - **Embeddings.** With an embedding model downloaded (the Project search slot, or the catalog's
//!   nomic-embed-text v2 MoE, #201), chunks are embedded in batches, outside the database lock,
//!   with nomic's task prefixes. Vectors of different models are never compared: a new model
//!   re-embeds the stored chunks (no file is read again). Without one, search is **keyword only**, and the sources under
//!   each answer say so and how to get better results (no silent degradation).
//! - **Retrieval.** For a chat in a project, the question's best excerpts go into the system
//!   prompt as quoted, cited, untrusted data (items the assembler renders), and what the
//!   answer was given is recorded ([`dn_knowledge::record_sources`]) for the UI.
//! - **Past chats** (#346): each live chat that isn't incognito is a source `chat:<id>` for
//!   `search_chats` ([`dn_memory::chats`]), kept in step at start and when a turn ends
//!   ([`chat_changed`]); a deleted or incognito chat leaves it.
//! - **Delete all** removes the index with the rest (`state.rs`).

use crate::error::{IpcError, IpcResult};
use crate::settings::Settings;
use crate::state::AppState;
use dn_core::Id;
use dn_core::model::Capability;
use dn_knowledge::{EmbedKind, Embedder, Index, QueryVector, SearchMode, SourceFile, Sources};
use dn_store::Connection;
use std::sync::{Arc, OnceLock, mpsc};

type AppStateRef<'a> = tauri::State<'a, Arc<AppState>>;

/// The catalog's embedding model, used when the Project search slot is empty: nomic-embed-text v2
/// MoE at Q5_K_M (#201; chosen by the evaluation in #128 and #194).
pub const DEFAULT_EMBED_MODEL: &str = "nomic-embed-text-v2-moe-q5_k_m";
/// The default before #201. Never used unless the user picks it for the Project search slot,
/// and never fills it (#219); its catalogue row says it is no longer the default.
pub const PREVIOUS_EMBED_MODEL: &str = "nomic-embed-text-v1.5-q4_k_m";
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

/// A chat changed (a turn ended, renamed, deleted or restored): bring its entry in the
/// past-chats index in step, in the background (#346).
pub fn chat_changed(conversation_id: Id) {
    if let Some(tx) = WORKER.get() {
        let _ = tx.send(Job::Chat(conversation_id));
    }
}

/// One chat's `chat:<id>` source: indexed while it's live and not incognito, removed otherwise.
fn index_chat(state: &AppState, conversation_id: Id) -> Result<(), String> {
    let db = state.db().map_err(|e| e.message)?;
    dn_memory::chats::index_chat(&db, conversation_id, None).map_err(err)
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
    let sources = read_files(state, &files);
    let db = state.db().map_err(|e| e.message)?;
    let report = Index::new(&db)
        .sync_source(&project_id.to_string(), &sources, None)
        .map_err(err)?;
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
fn read_files(state: &AppState, files: &[dn_store::project::ProjectFile]) -> Vec<SourceFile> {
    let Some(root) = state.project_files_root() else {
        return Vec::new();
    };
    files
        .iter()
        .filter(|f| f.size <= dn_knowledge::chunk::MAX_FILE_BYTES as u64)
        .filter_map(|f| {
            let path = dn_store::project::file_path(root, f);
            match std::fs::read(&path) {
                Ok(content) => Some(SourceFile {
                    file_id: f.id.to_string(),
                    display_path: f.name.clone(),
                    content,
                }),
                Err(e) => {
                    tracing::warn!("knowledge index: a project file's copy can't be read: {e}");
                    None
                }
            }
        })
        .collect()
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

/// Which embedding model to use: the Project search slot's local model, once it is
/// downloaded, and only that (#219: an empty slot is never filled by a default here).
/// `None`: keyword search only.
fn embed_model_id(state: &AppState) -> Result<Option<String>, String> {
    let Some(local) = state.models.local.as_ref() else {
        return Ok(None);
    };
    let settings = state.settings().map_err(|e| e.message)?;
    let Some(chosen) = settings.slot("embed") else {
        return Ok(None);
    };
    // Only local embedding models are supported here.
    let Some(id) = crate::local::catalogue_id(&chosen) else {
        return Ok(None);
    };
    Ok(local.is_ready(id).then(|| id.to_owned()))
}

/// The first suitable model fills an empty Project search slot, once (#219): the model the
/// user accepted in the offer once it is downloaded, else the only downloaded local embedding
/// model that fits. The earlier default (nomic v1.5, #201) never counts: it is no longer used
/// for search unless the user picks it. Returns whether `settings` changed (the caller saves
/// them).
pub fn fill_embed_slot(state: &AppState, settings: &mut Settings) -> Result<bool, IpcError> {
    let Some(local) = state.models.local.as_ref() else {
        return Ok(settings.fill_slot("embed", None));
    };
    let suitable: Vec<String> = local
        .ready()
        .into_iter()
        .filter(|e| {
            e.capabilities.contains(&Capability::Embedding)
                && !local.wont_fit(&e.id)
                && e.id != PREVIOUS_EMBED_MODEL
        })
        .map(|e| e.id)
        .collect();
    let accepted = dn_knowledge::get_pref(&*state.db()?, OFFER_KEY)
        .map_err(|e| IpcError::new("internal", e.to_string()))?
        .and_then(|v| v.strip_prefix("accepted:").map(str::to_owned))
        .filter(|id| suitable.contains(id));
    let pick = accepted.or_else(|| crate::settings::only_one(suitable));
    Ok(settings.fill_slot("embed", pick.map(|id| format!("local:{id}"))))
}

/// The embedding model, loaded on first use. `Ok(None)`: none is downloaded (keyword only).
/// A model that is downloaded but fails to load is an error, not keyword search. Blocking.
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

/// The embedding of `text` as a search query, made with the "Project search" model without
/// holding the database. `Ok(None)` with no embedding model downloaded (keyword search) or
/// an empty text. A model that's there but fails is an error, never keyword search instead.
/// Blocking.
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
    IpcError::new(
        "knowledge",
        "Searching the files failed. Try again, or check the embedding model in Settings › Models.",
    )
}

/// What a project chat's search takes from the embedding model: made by [`prepare_search`]
/// before the turn takes the database, so loading and running the model never happens with it
/// held (#1083). The default (no vector, keyword search) is for chats outside a project.
#[derive(Default)]
pub struct SearchPrep {
    /// An embedding model took part: the search is "hybrid", not "keyword".
    hybrid: bool,
    vector: Option<QueryVector>,
}

/// Loads the embedding model (when the chat is in a project and one is downloaded) and embeds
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
    let documents_kept = if let Some(project_id) = project_id {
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

// ---- the embedding-model offer (#171): never bundled, offered once when it helps.

/// Key of the remembered answer in dn-knowledge's prefs (cleared by Delete all).
const OFFER_KEY: &str = "embedding_model_offer";

/// The user's answer to "Turn on better search?".
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Offer {
    /// Not answered yet: the project view may ask (once).
    Ask,
    /// "Not now": never asked again (Settings › Models still offers it).
    Declined,
    Accepted,
    /// Accepted for an earlier model (nomic v1.5 before #201), and the current one isn't
    /// downloaded: asked once more, because the new model is a new download. Until then
    /// search is keyword only, and the answers say so.
    Upgrade,
}

/// The stored answer for `model_id`. Stored values: `declined`, `accepted:<model id>`, and
/// plain `accepted` (from before #201, when the only offered model was nomic v1.5).
fn offer(db: &Connection, model_id: &str, ready: bool) -> Result<Offer, String> {
    let stored = dn_knowledge::get_pref(db, OFFER_KEY).map_err(err)?;
    Ok(match stored.as_deref() {
        None => Offer::Ask,
        Some("declined") => Offer::Declined,
        Some(v) if v.strip_prefix("accepted:") == Some(model_id) || ready => Offer::Accepted,
        Some(_) => Offer::Upgrade,
    })
}

/// The embedding model the offer is about: the Project search slot's local model, or the
/// catalog default.
fn offered_model_id(state: &AppState) -> Result<String, String> {
    let settings = state.settings().map_err(|e| e.message)?;
    Ok(settings
        .slot("embed")
        .and_then(|m| crate::local::catalogue_id(&m).map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_EMBED_MODEL.to_owned()))
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct OfferedModel {
    pub id: String,
    pub name: String,
    /// Download size in bytes (shown as "371 MB").
    pub size: u64,
    /// Licence id from the model card (shown with the offer; accepted by downloading).
    pub license: String,
    pub state: crate::local::DownloadState,
}

impl OfferedModel {
    fn of(r: crate::local::LocalModelRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            size: r.size,
            license: r.license,
            state: r.state,
        }
    }
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmbedProgress {
    pub done: u64,
    pub total: u64,
}

/// What the UI needs for the offer and the progress of "improving search".
#[derive(serde::Serialize, Clone, Debug)]
pub struct KnowledgeStatus {
    pub offer: Offer,
    /// `None`: no local models in this build (nothing to offer).
    pub model: Option<OfferedModel>,
    /// While the model is installed and the index isn't fully embedded by it yet.
    pub embedding: Option<EmbedProgress>,
}

/// The offer and progress. If the model is installed and chunks still wait for it (e.g. it
/// was just downloaded), embedding them is queued here.
pub fn status(state: &AppState) -> Result<KnowledgeStatus, String> {
    // A model downloaded since (from the offer or the model list) may fill the slot now.
    let mut settings = state.settings().map_err(|e| e.message)?;
    if fill_embed_slot(state, &mut settings).map_err(|e| e.message)? {
        state.save_settings(&settings).map_err(|e| e.message)?;
    }
    let id = offered_model_id(state)?;
    let rows = state
        .models
        .local
        .as_ref()
        .map(|local| local.rows())
        .unwrap_or_default();
    let model = rows
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .map(OfferedModel::of);
    let ready = matches!(
        model.as_ref().map(|m| &m.state),
        Some(crate::local::DownloadState::Ready)
    );
    let offer = offer(&*state.db().map_err(|e| e.message)?, &id, ready)?;
    let embedding = if ready {
        let (done, total) = dn_knowledge::embedding_counts(
            &*state.db().map_err(|e| e.message)?,
            &format!("local:{id}"),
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
        offer,
        model,
        embedding,
    })
}

/// "Download" (`accept`) or "Not now". Download starts the normal verified download of the
/// model; once it is ready, [`status`] queues embedding the existing chunks (re-embedding
/// those an earlier model embedded, from the stored text).
pub fn answer_offer(state: &AppState, accept: bool) -> Result<(), String> {
    let id = offered_model_id(state)?;
    dn_knowledge::set_pref(
        &*state.db().map_err(|e| e.message)?,
        OFFER_KEY,
        &if accept {
            format!("accepted:{id}")
        } else {
            "declined".to_owned()
        },
    )
    .map_err(err)?;
    if !accept {
        return Ok(());
    }
    let local = state
        .models
        .local
        .as_ref()
        .ok_or("local models aren't available in this build")?;
    if !local.is_ready(&id) {
        local.download(&id)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn knowledge_status(state: AppStateRef<'_>) -> IpcResult<KnowledgeStatus> {
    crate::commands::blocking(&state, |s| {
        status(s).map_err(|e| IpcError::new("knowledge", e))
    })
    .await
}

#[tauri::command]
pub async fn knowledge_offer(state: AppStateRef<'_>, accept: bool) -> IpcResult<()> {
    crate::commands::blocking(&state, move |s| {
        answer_offer(s, accept).map_err(|e| IpcError::new("knowledge", e))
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
    Ok(Some(ShownSources {
        sources,
        documents_left_out,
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
                dn_memory::chats::index_chat(&db, c, None).unwrap();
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
    fn not_now_is_remembered_and_never_asked_again() {
        let st = AppState::in_memory().unwrap();
        assert_eq!(status(&st).unwrap().offer, Offer::Ask);
        answer_offer(&st, false).unwrap();
        assert_eq!(status(&st).unwrap().offer, Offer::Declined);
        assert_eq!(
            status(&st).unwrap().offer,
            Offer::Declined,
            "it stays declined"
        );
    }

    #[test]
    fn nomic_gets_its_task_prefixes_and_other_models_none() {
        for id in [DEFAULT_EMBED_MODEL, PREVIOUS_EMBED_MODEL] {
            let id = format!("local:{id}");
            assert_eq!(prefix(&id, EmbedKind::Document), "search_document: ");
            assert_eq!(prefix(&id, EmbedKind::Query), "search_query: ");
        }
        assert_eq!(prefix("local:bge-small", EmbedKind::Query), "");
    }

    #[test]
    fn the_default_is_nomic_v2_q5_k_m_pinned_in_the_catalogue() {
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
        // The old default stays listed only so a downloaded copy can be seen and removed.
        assert!(c.get(PREVIOUS_EMBED_MODEL).is_some());
    }

    #[test]
    fn the_stored_answer_maps_to_the_offer() {
        let st = AppState::in_memory().unwrap();
        let db = st.db().unwrap();
        let v2 = DEFAULT_EMBED_MODEL;
        assert_eq!(offer(&db, v2, false).unwrap(), Offer::Ask);
        for (stored, ready, want) in [
            ("declined", false, Offer::Declined),
            ("declined", true, Offer::Declined),
            // Before #201 "accepted" meant nomic v1.5: the new model is a new download.
            ("accepted", false, Offer::Upgrade),
            ("accepted", true, Offer::Accepted),
            (
                "accepted:nomic-embed-text-v1.5-q4_k_m",
                false,
                Offer::Upgrade,
            ),
            (
                "accepted:nomic-embed-text-v2-moe-q5_k_m",
                false,
                Offer::Accepted,
            ),
        ] {
            dn_knowledge::set_pref(&db, OFFER_KEY, stored).unwrap();
            assert_eq!(
                offer(&db, v2, ready).unwrap(),
                want,
                "{stored} ready={ready}"
            );
        }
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

    /// The Project search slot gets the first suitable model once (#219), never the retired
    /// v1.5, never one of several, and the offer's accepted model when it is downloaded.
    #[test]
    fn the_first_search_model_fills_the_slot_once() {
        let embed = |st: &AppState| st.settings().unwrap().slots.get("embed").cloned();
        let q8 = "nomic-embed-text-v2-moe-q8_0";
        // Only v1.5 (an existing user): not filled, search stays keyword only.
        let dir = std::env::temp_dir().join(format!("dn-knowledge-fill-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        with_downloaded(&mut st, &dir, &[PREVIOUS_EMBED_MODEL]);
        status(&st).unwrap();
        assert_eq!(embed(&st), None);
        // Two suitable models and nothing chosen: the slot stays empty.
        with_downloaded(
            &mut st,
            &dir,
            &[PREVIOUS_EMBED_MODEL, DEFAULT_EMBED_MODEL, q8],
        );
        status(&st).unwrap();
        assert_eq!(embed(&st), None);
        assert_eq!(embed_model_id(&st).unwrap(), None);
        // ...unless the user accepted one of them in the offer.
        dn_knowledge::set_pref(&st.db().unwrap(), OFFER_KEY, &format!("accepted:{q8}")).unwrap();
        status(&st).unwrap();
        assert_eq!(embed(&st), Some(format!("local:{q8}")));
        let _ = std::fs::remove_dir_all(&dir);
        // One model, then another: the first stays.
        let dir = std::env::temp_dir().join(format!("dn-knowledge-fill-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        with_downloaded(&mut st, &dir, &[q8]);
        status(&st).unwrap();
        assert_eq!(embed(&st), Some(format!("local:{q8}")));
        with_downloaded(&mut st, &dir, &[q8, DEFAULT_EMBED_MODEL]);
        status(&st).unwrap();
        assert_eq!(embed(&st), Some(format!("local:{q8}")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The search model downloaded from the model list (not through the offer), whatever was
    /// answered before, and with the Project search slot empty or set to it: it is ready, it is
    /// the one search uses, and nothing offers it again.
    #[test]
    fn a_search_model_downloaded_from_the_model_list_is_ready_and_used() {
        let answers = [None, Some("declined"), Some("accepted")];
        for (stored, slot) in answers.iter().flat_map(|a| [(*a, false), (*a, true)]) {
            let dir = std::env::temp_dir().join(format!("dn-knowledge-list-{}", Id::new()));
            let mut st = AppState::in_memory().unwrap();
            with_downloaded(&mut st, &dir, &[DEFAULT_EMBED_MODEL]);
            if let Some(v) = stored {
                dn_knowledge::set_pref(&st.db().unwrap(), OFFER_KEY, v).unwrap();
            }
            if slot {
                let mut settings = st.settings().unwrap();
                settings
                    .slots
                    .insert("embed".into(), format!("local:{DEFAULT_EMBED_MODEL}"));
                st.save_settings(&settings).unwrap();
            }
            let stored = (stored, slot);
            let s = status(&st).unwrap();
            let m = s.model.expect("offered model");
            assert_eq!(m.id, DEFAULT_EMBED_MODEL, "{stored:?}");
            assert_eq!(m.state, crate::local::DownloadState::Ready, "{stored:?}");
            assert_ne!(s.offer, Offer::Upgrade, "{stored:?}");
            assert_eq!(
                embed_model_id(&st).unwrap().as_deref(),
                Some(DEFAULT_EMBED_MODEL),
                "{stored:?}"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_v15_index_is_never_searched_with_v15_and_re_embeds_with_v2_after_the_download() {
        let dir = std::env::temp_dir().join(format!("dn-knowledge-v2-{}", Id::new()));
        let mut st = AppState::in_memory().unwrap();
        // An existing user: accepted the offer before #201, nomic v1.5 downloaded, and the
        // project's passages embedded with it.
        with_downloaded(&mut st, &dir, &[PREVIOUS_EMBED_MODEL]);
        let v15 = format!("local:{PREVIOUS_EMBED_MODEL}");
        let v2 = format!("local:{DEFAULT_EMBED_MODEL}");
        {
            let db = st.db().unwrap();
            dn_knowledge::set_pref(&db, OFFER_KEY, "accepted").unwrap();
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
        embed_pending_with(&st, &Fake("local:nomic-embed-text-v1.5-q4_k_m"), None).unwrap();
        let counts =
            |st: &AppState, m: &str| dn_knowledge::embedding_counts(&st.db().unwrap(), m).unwrap();
        assert_eq!(counts(&st, &v15), (1, 1));

        // v1.5 is no fallback: until v2 is downloaded, search is keyword only (and says so).
        assert_eq!(embed_model_id(&st).unwrap(), None);
        let s = status(&st).unwrap();
        assert_eq!(
            s.offer,
            Offer::Upgrade,
            "asked once more, for the new download"
        );
        let m = s.model.unwrap();
        assert_eq!(m.id, DEFAULT_EMBED_MODEL);
        assert_eq!((m.size, m.license.as_str()), (370_828_256, "apache-2.0"));
        assert_eq!(m.state, crate::local::DownloadState::NotDownloaded);
        assert!(s.embedding.is_none());

        // After the user's download: v2 is used, and the stored chunks are re-embedded with
        // it (no project-files folder exists, so no file can be read).
        with_downloaded(&mut st, &dir, &[PREVIOUS_EMBED_MODEL, DEFAULT_EMBED_MODEL]);
        assert!(st.project_files_root().is_none());
        // The status read fills the empty slot with v2, the one suitable model (#219).
        let s = status(&st).unwrap();
        assert_eq!(st.settings().unwrap().slots.get("embed"), Some(&v2));
        assert_eq!(
            embed_model_id(&st).unwrap().as_deref(),
            Some(DEFAULT_EMBED_MODEL)
        );
        assert_eq!(s.offer, Offer::Accepted);
        assert_eq!(s.embedding, Some(EmbedProgress { done: 0, total: 1 }));
        embed_pending_with(&st, &Fake("local:nomic-embed-text-v2-moe-q5_k_m"), None).unwrap();
        assert_eq!(counts(&st, &v2), (1, 1));
        assert_eq!(
            counts(&st, &v15),
            (0, 1),
            "no v1.5 vector is left to mix in"
        );
        let s = status(&st).unwrap();
        assert!(s.embedding.is_none());
        // "Download" records the model it was for.
        answer_offer(&st, true).unwrap();
        assert_eq!(
            dn_knowledge::get_pref(&st.db().unwrap(), OFFER_KEY)
                .unwrap()
                .as_deref(),
            Some("accepted:nomic-embed-text-v2-moe-q5_k_m")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_an_embedding_model_search_is_keyword_only_and_recorded_as_such() {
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

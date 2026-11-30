//! `dn bench-search`: does an embedding model make past-chat search and memory recall
//! better than keyword search (BM25) alone (#517)? Embeddings are derived data that
//! ADR-0022 makes us tag and purge, so they stay only where they clearly win.
//!
//! Two sets, each question with one right document:
//! - **passages** (`search_passages_set.json`): 40 chat-like excerpts in English, German,
//!   French and Spanish, like the chunks `search_chats` searches;
//! - **memory** (`search_memory_set.json`): 50 short facts like memory items, in the same
//!   four languages.
//!
//! Each has about 100 questions that use the text's words or paraphrase them, in the text's
//! language or another one.
//!
//! Each runs through the real code: the knowledge index (`dn_knowledge::Index`, which chat
//! search uses) for keyword and hybrid (BM25 and vectors fused by reciprocal rank), and for
//! memory also the memory store's own keyword search (`dn_memory::search_ranked`, what
//! recall uses today). The report gives recall@1, recall@3 and MRR per mode and language
//! pair, and the questions each mode missed.

use crate::bench::{gguf_json, machine_json, now};
use crate::embed_eval::prefixes;
use crate::resolve_model;
use clap::Args;
use dn_inference::{InferenceBackend, LlamaCppBackend, LoadOptions, ModelSpec};
use dn_knowledge::{Index, QueryVector, SourceFile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const PASSAGES: &str = include_str!("search_passages_set.json");
const MEMORY: &str = include_str!("search_memory_set.json");
const SOURCE: &str = "bench";

#[derive(Args)]
pub struct SearchArgs {
    /// GGUF path or downloaded catalogue id of an embedding model.
    model: String,
    /// Report path (default: search-<model>.json).
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Load a model whose check found Warnings. Blocked models are never loaded.
    #[arg(long)]
    accept_model_warnings: bool,
}

#[derive(Deserialize)]
struct Set {
    docs: Vec<Doc>,
    queries: Vec<Query>,
}

#[derive(Deserialize)]
struct Doc {
    id: String,
    #[serde(default)]
    subject: Option<String>,
    text: String,
}

impl Doc {
    fn content(&self) -> String {
        match &self.subject {
            Some(s) => format!("{s}: {}", self.text),
            None => self.text.clone(),
        }
    }
}

#[derive(Deserialize)]
struct Query {
    lang: String,
    text: String,
    doc: String,
}

/// Scores from the 1-based rank of the right document per question (`None`: not found).
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Scores {
    pub n: usize,
    pub recall_at_1: f64,
    pub recall_at_3: f64,
    pub mrr: f64,
    pub not_found: usize,
}

pub fn scores(ranks: &[Option<usize>]) -> Scores {
    let n = ranks.len().max(1) as f64;
    let within = |k: usize| ranks.iter().filter(|r| r.is_some_and(|r| r <= k)).count() as f64 / n;
    Scores {
        n: ranks.len(),
        recall_at_1: within(1),
        recall_at_3: within(3),
        mrr: ranks
            .iter()
            .map(|r| r.map_or(0.0, |r| 1.0 / r as f64))
            .sum::<f64>()
            / n,
        not_found: ranks.iter().filter(|r| r.is_none()).count(),
    }
}

/// The 1-based rank of `right` in `ids`, best first, counting each document once.
pub fn rank_of(ids: &[String], right: &str) -> Option<usize> {
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if !seen.contains(&id.as_str()) {
            seen.push(id);
        }
        if id == right {
            return Some(seen.len());
        }
    }
    None
}

#[derive(Serialize, Default)]
struct ModeReport {
    overall: Scores,
    by_lang: BTreeMap<String, Scores>,
    misses: Vec<serde_json::Value>,
}

fn report(queries: &[Query], ranks: &[Option<usize>]) -> ModeReport {
    let mut by: BTreeMap<String, Vec<Option<usize>>> = BTreeMap::new();
    let mut misses = vec![];
    for (q, r) in queries.iter().zip(ranks) {
        by.entry(q.lang.clone()).or_default().push(*r);
        if *r != Some(1) {
            misses.push(serde_json::json!({"query": q.text, "lang": q.lang, "rank": r}));
        }
    }
    ModeReport {
        overall: scores(ranks),
        by_lang: by.into_iter().map(|(k, v)| (k, scores(&v))).collect(),
        misses,
    }
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    unix_time: u64,
    model: serde_json::Value,
    machine: serde_json::Value,
    query_prefix: String,
    doc_prefix: String,
    /// Results asked of each search (the index's most).
    k: usize,
    /// Per set, per mode: `keyword` and `hybrid` through the knowledge index, and for
    /// memory `memory_keyword`, the memory store's own search.
    sets: BTreeMap<String, BTreeMap<String, ModeReport>>,
}

fn parse(json: &str, name: &str) -> Result<Set, String> {
    serde_json::from_str(json).map_err(|e| format!("{name}: {e}"))
}

pub async fn run(a: SearchArgs) -> Result<(), String> {
    let passages = parse(PASSAGES, "search_passages_set.json")?;
    let memory = parse(MEMORY, "search_memory_set.json")?;
    let path = resolve_model(&a.model)?;
    let checked = crate::check_model(&path, a.accept_model_warnings).await?;
    let file = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (qp, dp) = prefixes(&file);
    let backend = LlamaCppBackend::new();
    checked.confirm()?;
    let h = backend
        .load(
            &ModelSpec::gguf(&path),
            &LoadOptions {
                n_ctx: Some(2048),
                ..Default::default()
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let k = dn_knowledge::MAX_RESULTS;
    let mut sets = BTreeMap::new();
    for (name, set) in [("passages", &passages), ("memory", &memory)] {
        let conn = dn_store::open_in_memory(&[
            dn_store::MigrationSet::new("knowledge", dn_knowledge::migrations()),
            dn_store::MigrationSet::new("memory", dn_memory::migrations()),
        ])
        .map_err(|e| e.to_string())?;
        let idx = Index::new(&conn);
        let files: Vec<SourceFile> = set
            .docs
            .iter()
            .map(|d| SourceFile {
                file_id: d.id.clone(),
                display_path: d.id.clone(),
                content: d.content().into_bytes(),
            })
            .collect();
        idx.sync_source(SOURCE, &files, None)
            .map_err(|e| e.to_string())?;
        // Embed every chunk the way the app does: the model's document prefix, then store.
        let pending = idx
            .pending_embeddings(Some(SOURCE), &file, 0, 10_000)
            .map_err(|e| e.to_string())?;
        let doc_texts: Vec<String> = pending.iter().map(|(_, t)| format!("{dp}{t}")).collect();
        let vecs = backend
            .embed(&h, &doc_texts)
            .await
            .map_err(|e| e.to_string())?;
        let dim = vecs.first().map(Vec::len).unwrap_or(0);
        let items: Vec<(i64, String, Vec<f32>)> = pending
            .into_iter()
            .zip(vecs)
            .map(|((id, t), v)| (id, t, v))
            .collect();
        idx.store_embeddings(&file, dim, &items)
            .map_err(|e| e.to_string())?;
        let q_texts: Vec<String> = set
            .queries
            .iter()
            .map(|q| format!("{qp}{}", q.text))
            .collect();
        let qvecs = backend
            .embed(&h, &q_texts)
            .await
            .map_err(|e| e.to_string())?;
        let mut keyword = vec![];
        let mut hybrid = vec![];
        for (q, v) in set.queries.iter().zip(qvecs) {
            let ids = |hits: Vec<dn_knowledge::Hit>| -> Vec<String> {
                hits.into_iter().map(|h| h.file_id).collect()
            };
            let kw = idx
                .search_with(&[SOURCE], &q.text, k, None)
                .map_err(|e| e.to_string())?;
            keyword.push(rank_of(&ids(kw), &q.doc));
            let qv = QueryVector {
                model_id: file.clone(),
                values: v,
            };
            let hy = idx
                .search_with(&[SOURCE], &q.text, k, Some(&qv))
                .map_err(|e| e.to_string())?;
            hybrid.push(rank_of(&ids(hy), &q.doc));
        }
        let mut modes = BTreeMap::new();
        modes.insert("keyword".to_owned(), report(&set.queries, &keyword));
        modes.insert("hybrid".to_owned(), report(&set.queries, &hybrid));
        if name == "memory" {
            // The memory store's own keyword search, over the same facts as items.
            let mut by_item: BTreeMap<String, String> = BTreeMap::new();
            for d in &set.docs {
                let it = dn_memory::add_user(
                    &conn,
                    dn_memory::Scope::Account,
                    dn_memory::Kind::Fact,
                    d.subject.as_deref().unwrap_or(""),
                    &d.text,
                    None,
                )
                .map_err(|e| e.to_string())?;
                by_item.insert(it.id, d.id.clone());
            }
            let mut ranks = vec![];
            for q in &set.queries {
                let ids: Vec<String> = dn_memory::search_ranked(&conn, &q.text, k)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .filter_map(|i| by_item.get(&i).cloned())
                    .collect();
                ranks.push(rank_of(&ids, &q.doc));
            }
            modes.insert("memory_keyword".to_owned(), report(&set.queries, &ranks));
        }
        sets.insert(name.to_owned(), modes);
    }
    backend.unload(h).await.map_err(|e| e.to_string())?;

    for (name, modes) in &sets {
        for (mode, r) in modes {
            let s = &r.overall;
            println!(
                "{name:8} {mode:14} n={:2} R@1 {:.2} R@3 {:.2} MRR {:.3} not found {}",
                s.n, s.recall_at_1, s.recall_at_3, s.mrr, s.not_found
            );
            for (lang, s) in &r.by_lang {
                println!(
                    "           {lang:6} n={:2} R@1 {:.2} R@3 {:.2} MRR {:.3}",
                    s.n, s.recall_at_1, s.recall_at_3, s.mrr
                );
            }
        }
    }
    let report = Report {
        schema: "dn.bench-search.v1",
        unix_time: now(),
        model: gguf_json(&path)?,
        machine: machine_json(),
        query_prefix: qp.to_owned(),
        doc_prefix: dp.to_owned(),
        k,
        sets,
    };
    let out = a.out.unwrap_or_else(|| {
        PathBuf::from(format!(
            "search-{}.json",
            path.file_stem()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default()
        ))
    });
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&out, json + "\n").map_err(|e| format!("{}: {e}", out.display()))?;
    println!("report: {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sets_are_consistent() {
        for (json, name) in [(PASSAGES, "passages"), (MEMORY, "memory")] {
            let s = parse(json, name).unwrap();
            for q in &s.queries {
                assert!(s.docs.iter().any(|d| d.id == q.doc), "{name}: {}", q.doc);
            }
        }
    }

    #[test]
    fn ranks_count_each_document_once() {
        let ids: Vec<String> = ["a", "a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(rank_of(&ids, "b"), Some(2));
        assert_eq!(rank_of(&ids, "z"), None);
        let s = scores(&[Some(1), Some(3), None]);
        assert_eq!(s.not_found, 1);
        assert!((s.recall_at_3 - 2.0 / 3.0).abs() < 1e-9);
        assert!((s.mrr - (1.0 + 1.0 / 3.0) / 3.0).abs() < 1e-9);
    }
}

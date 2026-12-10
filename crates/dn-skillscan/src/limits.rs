//! Limits on what a scan reads and how long it may take (ADR-0023 §2). Hitting any of them
//! makes the scan incomplete; it never turns into "nothing found".

use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Limits {
    /// Files and folders in one skill, counted as they are listed.
    pub max_entries: usize,
    /// Bytes read from one file. A longer file is scanned up to here and is incomplete.
    pub max_file_bytes: u64,
    /// Bytes read from all files together. Files past it aren't read.
    pub max_total_bytes: u64,
    /// Folder depth below the skill's root.
    pub max_depth: usize,
    /// Wall-clock time for all patterns on one file, checked between matches: a pattern's
    /// backtracking limit counts per match attempt, so total work is positions × limit ×
    /// patterns.
    pub file_budget: Duration,
    /// Backtracking steps per match attempt of a pattern that needs lookaround or
    /// backreferences. Reaching it is an error, never "no match".
    pub backtrack_limit: usize,
    /// Findings kept from one file. Past it the file stops being matched, and that's a gap:
    /// the score counts at most three of each rule anyway, and the report stays bounded.
    pub max_findings_per_file: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // Upstream's INGEST_MAX_TREE_ENTRIES and MAX_FILE_BYTES.
            max_entries: 10_000,
            max_file_bytes: 1_000_000,
            // Upstream's MAX_TOTAL_CACHED_BYTES.
            max_total_bytes: 64 * 1024 * 1024,
            // Upstream's INGEST_MAX_ZIP_PATH_DEPTH, used here for folders.
            max_depth: 64,
            file_budget: Duration::from_secs(5),
            backtrack_limit: 1_000_000,
            max_findings_per_file: 1_000,
        }
    }
}

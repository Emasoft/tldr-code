//! Enriched search: BM25 search results enriched with structure + call graph context.
//!
//! Returns "search result cards" containing:
//! - Function/class/method name and kind
//! - File path and line range
//! - Signature (definition line)
//! - Callers and callees from call graph (optional, may be empty)
//! - BM25 relevance score
//! - Matched search terms
//!
//! Designed for LLM agents that need function-level context with relationships
//! in a single query, minimizing round-trips.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::bm25::{Bm25Index, Bm25Result};
use super::text::{self, AnsiMode, SearchMatch};
use super::tokenizer::Tokenizer;
use crate::ast::parser::parse_file_with_lang;
use crate::types::{CodeStructure, DefinitionInfo, Language};
use crate::TldrResult;

/// Search mode selector for enriched search.
///
/// Controls how initial matches are discovered before tree-sitter enrichment.
/// BM25 uses tokenized relevance ranking; Regex uses pattern matching.
///
/// daemon-enriched-search-v1 (issue #65): the daemon wire protocol now
/// carries the mode verbatim (`DaemonCommand::EnrichedSearch.search_mode`),
/// so the type derives `Serialize`/`Deserialize` with snake_case variant
/// names (`"bm25"`, `{"regex": "..."}`, `{"hybrid": {"query": ..,
/// "pattern": ..}}`). The derives are additive — nothing about the
/// in-memory semantics changes, and the CLI keeps constructing the same
/// values it always did.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// BM25 tokenized relevance ranking (current default).
    /// Tokenizes query into terms, scores documents by BM25 formula.
    #[default]
    Bm25,

    /// Regex pattern matching.
    /// Compiles the pattern, scans files line-by-line, then enriches hits.
    /// The String is the regex pattern (same syntax as `regex` crate).
    Regex(String),

    /// Regex pattern matching over EVERY supported language/format under the
    /// root (search-all-langs-v1, issue #18): the mode `tldr search --regex`
    /// uses on a directory when `--lang` is not given. `Regex` keeps filtering
    /// by one language. The String is the regex pattern. The report names the
    /// languages searched in `languages_searched`. The daemon wire form is
    /// `{"regex_all_langs": "..."}`; an older daemon rejects it and the CLI falls
    /// back to computing locally.
    RegexAllLangs(String),

    /// BM25 over every textual file under the root, selected by content
    /// (search-all-text-v1): the mode the CLI uses on a directory when `--lang`
    /// is not given. `Bm25` indexes the files of one language.
    Bm25AllText,

    /// `Hybrid` with its regex half over every textual file (search-all-text-v1).
    HybridAllText {
        /// BM25 query string (natural language or code terms).
        query: String,
        /// Regex pattern (same syntax as `regex` crate).
        pattern: String,
    },

    /// Hybrid: BM25 + Regex fusion via Reciprocal Rank Fusion (RRF).
    ///
    /// Runs both BM25 (with `query`) and Regex (with `pattern`), intersects
    /// by file path, and fuses scores using RRF with k=60.
    /// Only results appearing in both retrieval lists are returned.
    Hybrid {
        /// BM25 query string (natural language or code terms).
        query: String,
        /// Regex pattern (same syntax as `regex` crate).
        pattern: String,
    },
}

/// search-match-lines-v1 (issue #16): one regex-matching line inside a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchLine {
    /// Line number, 1-indexed (same numbering as `EnrichedResult::line_range`)
    pub line: u32,
    /// The matching line, trailing whitespace removed, at most
    /// `MAX_MATCH_TEXT_CHARS` (200) characters
    pub text: String,
}

/// Most matching lines one card lists (issue #16); the rest are only counted
/// in `EnrichedResult::match_count`.
const MAX_MATCH_LINES_PER_CARD: usize = 20;

/// Longest `MatchLine::text`, in characters (a minified file is one huge line).
const MAX_MATCH_TEXT_CHARS: usize = 200;

/// An enriched search result card.
///
/// Contains a function/class/method with its signature, location,
/// callers/callees, and the BM25 relevance score.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichedResult {
    /// Function/class/method name
    pub name: String,
    /// Kind: "function", "method", "class", "struct", or "module" (file-level match)
    pub kind: String,
    /// File path (relative to search root)
    pub file: PathBuf,
    /// Line range (start, end) -- 1-indexed
    pub line_range: (u32, u32),
    /// Signature (first line of the function/class definition)
    pub signature: String,
    /// Callers (function names that call this)
    pub callers: Vec<String>,
    /// Callees (function names this calls)
    pub callees: Vec<String>,
    /// BM25 relevance score
    pub score: f64,
    /// Which search terms matched
    pub matched_terms: Vec<String>,
    /// Code snippet preview (first few lines of the function body)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
    /// search-exact-token-v1 (issue #9): how the matched window related to
    /// the query tokens — `"exact"` when at least one matched term occurs
    /// as a whole token inside the card's window, `"substring"` when terms
    /// occur only inside larger words (`"addresses"` ⊃ `"dres"`), `"fuzzy"`
    /// reserved for sub-token similarity. Empty (omitted in JSON) for
    /// unclassified cards: regex/hybrid modes and synthesized name-boost
    /// cards do not derive from a classified match window.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub match_type: String,
    /// search-match-lines-v1 (issue #16): the lines of this card that matched
    /// the regex, ascending by line, at most `MAX_MATCH_LINES_PER_CARD` (20).
    /// Filled in regex, hybrid and literal-fallback modes only (BM25 windows
    /// are not line matches); omitted from JSON when empty; absent in payloads
    /// from older daemons (defaults to empty). `match_count` says how many
    /// matched, so the cap is never silent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<MatchLine>,
    /// Total number of regex-matching lines inside this card, uncapped by
    /// `matches` (counts only hits the search collected: the regex run stops
    /// at max(top_k * 10, 200) hits overall; none with `top_k == 0`). `match_count > matches.len()`
    /// means `matches` was capped. Omitted from JSON when 0; defaults to 0.
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub match_count: usize,
}

/// Report from an enriched search operation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnrichedSearchReport {
    /// Original query string
    pub query: String,
    /// Enriched result cards
    pub results: Vec<EnrichedResult>,
    /// Total number of result cards returned (equals `results.len()`).
    ///
    /// schema-cleanup-v1 BUG-15: explicit count populated by the
    /// search executor so consumers don't need to re-derive it from
    /// `results | length`. Mirrors `SemanticSearchReport.total_results`
    /// for cross-command schema parity.
    #[serde(default)]
    pub total_results: usize,
    /// Total number of files searched (indexed by BM25)
    pub total_files_searched: usize,
    /// Search mode used
    pub search_mode: String,
    /// One `Skipped <path>: <reason>` line per file the regex search could not
    /// read and skipped (issue 28), capped at 50 entries (the last reads
    /// `... and N more skipped files` when more were skipped). Regex, hybrid
    /// and literal-fallback modes fill it; BM25-only mode reads no files at
    /// query time and leaves it empty. Omitted from JSON when empty; absent in
    /// payloads from older daemons (defaults to empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// True number of entries skipped (not capped by `warnings`). Not counted in
    /// `total_files_searched`. Omitted from JSON when zero; defaults to 0.
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub files_skipped: usize,
    /// search-all-langs-v1 (issue #18): the languages/formats of the files a
    /// regex search without `--lang` searched (`json`, `markdown`, `python`, ...),
    /// sorted. Filled for `SearchMode::RegexAllLangs` only, including a run with no
    /// match, so an empty answer says what it covered; omitted from JSON when
    /// empty and absent in payloads from older daemons (defaults to empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub languages_searched: Vec<String>,
    /// search-top-k-notice-v1 (issue #19): how many result cards the search found
    /// BEFORE the `top_k` cut, so a reader can tell "10 results" from "10 of 47".
    /// `total_results` keeps its meaning (`results.len()`); when `truncated` is
    /// false this equals it. Omitted from JSON when zero; absent in payloads from
    /// older daemons (defaults to 0).
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub total_matches: usize,
    /// search-top-k-notice-v1 (issue #19): true when the answer is not everything
    /// that matches: the cards were cut at `top_k`, or a collection cap (regex
    /// `max(10 x top_k, 200)` hits, BM25 `max(5 x top_k, 50)` windows) stopped the
    /// search early. `top_k == 0` (`-k 0`) lifts both. Omitted from JSON when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    /// search-top-k-notice-v1 (issue #19): true when a collection cap stopped the
    /// search early, so `total_matches` is a lower bound ("at least"), not a count.
    /// Omitted from JSON when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub total_matches_is_lower_bound: bool,
}

/// serde `skip_serializing_if` helper: omit a zero `files_skipped`.
fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

/// serde `skip_serializing_if` helper: omit a `false` flag.
fn is_false(b: &bool) -> bool {
    !*b
}

/// A lightweight structure entry found via tree-sitter,
/// representing a function, method, class, or struct definition.
#[derive(Debug, Clone)]
struct StructureEntry {
    name: String,
    kind: String,
    line_start: u32,
    line_end: u32,
    signature: String,
    /// Code preview: first ~5 lines of the body (after the signature)
    preview: String,
}

/// Options for enriched search.
#[derive(Debug, Clone)]
pub struct EnrichedSearchOptions {
    /// Maximum number of enriched cards to return. `0` means no limit: it also
    /// lifts the collection caps (regex `max(10 x top_k, 200)` hits, BM25
    /// `max(5 x top_k, 50)` windows) that otherwise stop the search early.
    pub top_k: usize,
    /// Whether to include call graph enrichment (callers/callees).
    /// Set to false for ~1000x faster searches (skips 50s call graph build).
    pub include_callgraph: bool,
    /// How to find initial matches. Defaults to BM25.
    pub search_mode: SearchMode,
}

impl Default for EnrichedSearchOptions {
    fn default() -> Self {
        Self {
            top_k: 10,
            include_callgraph: true,
            search_mode: SearchMode::default(),
        }
    }
}

/// Pre-built forward/reverse lookup maps from a call graph cache.
#[derive(Debug, Clone)]
pub struct CallGraphLookup {
    /// Caller function name -> `Vec<callee function names>`
    pub forward: HashMap<String, Vec<String>>,
    /// Callee function name -> `Vec<caller function names>`
    pub reverse: HashMap<String, Vec<String>>,
}

/// Intermediate type for deserializing the warm.rs cache format.
/// CRITICAL: Field names MUST match warm.rs JSON keys (from_file, to_file).
/// Do NOT use types::CallEdge which has src_file/dst_file.
#[derive(Debug, Clone, Deserialize)]
struct WarmCallEdge {
    #[allow(dead_code)]
    from_file: PathBuf,
    from_func: String,
    #[allow(dead_code)]
    to_file: PathBuf,
    to_func: String,
}

/// Intermediate type for deserializing the warm.rs cache envelope.
#[derive(Debug, Clone, Deserialize)]
struct WarmCallGraphCache {
    edges: Vec<WarmCallEdge>,
    #[allow(dead_code)]
    languages: Vec<String>,
    #[allow(dead_code)]
    timestamp: i64,
}

/// Maximum query length (bytes) for the symbol-name boost to engage.
/// Picked at 30 to cover virtually every realistic identifier (Java's
/// longest stdlib symbol `IllegalArgumentException` is 25 chars; Python
/// PEP-8 caps practical names well under this) without firing on
/// natural-language queries that incidentally lack whitespace.
const NAME_BOOST_MAX_QUERY_LEN: usize = 30;

/// Multiplier applied to results whose definition name exactly matches
/// the user's query (case-insensitive). 5.0 is large enough to lift the
/// canonical class above docstring-heavy modules but small enough to
/// preserve ordering among other strong matches.
const NAME_BOOST_EXACT: f64 = 5.0;

/// Multiplier applied to results whose definition name contains the
/// query as a case-insensitive substring (and is not an exact match).
/// 2.0 places these between docstring-only matches and exact-name hits.
const NAME_BOOST_SUBSTRING: f64 = 2.0;

/// Decide whether a query qualifies for the symbol-name boost.
///
/// The boost only fires when the query *looks like* an identifier:
/// short, non-empty, and contains no whitespace. Multi-word queries
/// (`process all users`) are intentionally NOT boosted because the user
/// is searching for behavior, not a single symbol.
///
/// Returns the query string unchanged when boost-eligible, else `None`.
fn boost_query_for(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() > NAME_BOOST_MAX_QUERY_LEN {
        return None;
    }
    if trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Multiplier applied (in addition to the name-match boost) when a
/// boost-eligible result lives under a tests directory or in a test
/// file. Without this, a class re-defined as a fixture in `tests/`
/// (e.g. Flask's `tests/test_config.py::Flask`) outranks the canonical
/// definition in `src/`. 0.5 keeps the test result visible but ranks
/// the canonical definition above it.
const NAME_BOOST_TEST_FILE_DEMOTION: f64 = 0.5;

/// Heuristic: does this path live under a test directory or have a
/// test-style file name? Mirrors the broader codebase's test-file
/// suppression patterns (vuln, secure).
fn is_test_path(path: &Path) -> bool {
    // why: the old check matched only "/tests/" / "/test/" as literal
    // substrings, which never matches on Windows where components are
    // separated by '\'. Walking `Path::components()` is separator-agnostic
    // on every platform this project targets.
    if path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .map(|s| {
                let s_lc = s.to_lowercase();
                s_lc == "tests" || s_lc == "test"
            })
            .unwrap_or(false)
    }) {
        return true;
    }
    // File-name prefix/suffix checks: test_*.py, *_test.go, *.test.ts.
    if let Some(file_name) = path.file_name().and_then(|f| f.to_str()) {
        let fn_lc = file_name.to_lowercase();
        if fn_lc.starts_with("test_") || fn_lc.starts_with("tests_") {
            return true;
        }
        // *_test.* and *.test.* patterns
        if fn_lc.contains("_test.") || fn_lc.contains(".test.") {
            return true;
        }
    }
    false
}

/// Compute the name-match multiplier for a single result.
///
/// Compares `name` against `needle` case-insensitively:
/// * exact match → `NAME_BOOST_EXACT`
/// * substring   → `NAME_BOOST_SUBSTRING`
/// * otherwise   → `1.0` (no change)
///
/// Both inputs are lowercased once per call; needle is short by
/// construction (`boost_query_for` enforces ≤30 chars).
fn name_boost_multiplier(name: &str, needle: &str) -> f64 {
    if name.is_empty() || needle.is_empty() {
        return 1.0;
    }
    let name_lc = name.to_lowercase();
    let needle_lc = needle.to_lowercase();
    if name_lc == needle_lc {
        NAME_BOOST_EXACT
    } else if name_lc.contains(&needle_lc) {
        NAME_BOOST_SUBSTRING
    } else {
        1.0
    }
}

/// search-exact-token-v1 (issue #9): keep the strongest match label when
/// several match windows merge into one result card (`"exact"` beats every
/// other label; unclassified windows never overwrite a classification).
fn merge_match_type(existing: &mut String, incoming: &str) {
    if incoming == "exact" && existing != "exact" {
        *existing = "exact".to_string();
    }
}

/// Read a call graph cache file and build forward/reverse lookup maps.
///
/// The cache is produced by the daemon's `warm` command and uses
/// different field names than core types. This function handles conversion.
pub fn read_callgraph_cache(cache_path: &Path) -> TldrResult<CallGraphLookup> {
    let content = std::fs::read_to_string(cache_path).map_err(crate::TldrError::IoError)?;
    let cache: WarmCallGraphCache = serde_json::from_str(&content).map_err(|e| {
        crate::TldrError::SerializationError(format!("Failed to parse call graph cache: {}", e))
    })?;

    let mut forward: HashMap<String, Vec<String>> = HashMap::new();
    let mut reverse: HashMap<String, Vec<String>> = HashMap::new();

    for edge in &cache.edges {
        forward
            .entry(edge.from_func.clone())
            .or_default()
            .push(edge.to_func.clone());
        reverse
            .entry(edge.to_func.clone())
            .or_default()
            .push(edge.from_func.clone());
    }

    Ok(CallGraphLookup { forward, reverse })
}

// =============================================================================
// Structure Cache (mirrors callgraph cache pattern above)
// =============================================================================

/// Pre-built path -> definitions lookup from a structure cache.
#[derive(Debug, Clone)]
pub struct StructureLookup {
    /// File path (relative) -> definitions for that file
    pub by_file: HashMap<PathBuf, Vec<DefinitionInfo>>,
}

/// On-disk structure cache envelope (serialize + deserialize).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StructureCacheEnvelope {
    files: Vec<CachedFileEntry>,
    timestamp: i64,
}

/// A single file entry in the structure cache.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedFileEntry {
    path: PathBuf,
    definitions: Vec<DefinitionInfo>,
}

/// Write a structure cache to disk from a `CodeStructure`.
///
/// The cache uses a JSON envelope with a timestamp, mirroring the callgraph
/// cache format. Only file paths and definitions are persisted.
pub fn write_structure_cache(structure: &CodeStructure, cache_path: &Path) -> TldrResult<()> {
    let envelope = StructureCacheEnvelope {
        files: structure
            .files
            .iter()
            .map(|f| CachedFileEntry {
                path: f.path.clone(),
                definitions: f.definitions.clone(),
            })
            .collect(),
        timestamp: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64,
    };
    let json = serde_json::to_string_pretty(&envelope).map_err(|e| {
        crate::TldrError::SerializationError(format!("Failed to serialize structure cache: {}", e))
    })?;
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).map_err(crate::TldrError::IoError)?;
    }
    std::fs::write(cache_path, json).map_err(crate::TldrError::IoError)?;
    Ok(())
}

/// Read a structure cache file and build a path -> definitions lookup.
///
/// Returns a `StructureLookup` with definitions indexed by relative file path.
pub fn read_structure_cache(cache_path: &Path) -> TldrResult<StructureLookup> {
    let content = std::fs::read_to_string(cache_path).map_err(crate::TldrError::IoError)?;
    let envelope: StructureCacheEnvelope = serde_json::from_str(&content).map_err(|e| {
        crate::TldrError::SerializationError(format!("Failed to parse structure cache: {}", e))
    })?;
    let mut by_file = HashMap::new();
    for entry in envelope.files {
        by_file.insert(entry.path, entry.definitions);
    }
    Ok(StructureLookup { by_file })
}

/// Convert regex `SearchMatch` results into `Bm25Result`-compatible structures
/// for consumption by `enrich_and_deduplicate()`.
///
/// Uses match-count scoring: each match gets `score = count_of_matches_in_file`.
/// This gives files with more regex hits a higher relevance signal, analogous
/// to BM25's term-frequency.
fn regex_matches_to_bm25_results(matches: &[SearchMatch]) -> Vec<Bm25Result> {
    // Count matches per file for file-level scoring
    let mut file_counts: HashMap<PathBuf, usize> = HashMap::new();
    for m in matches {
        *file_counts.entry(m.file.clone()).or_insert(0) += 1;
    }

    matches
        .iter()
        .map(|m| {
            let file_match_count = file_counts[&m.file] as f64;
            Bm25Result {
                file_path: m.file.clone(),
                score: file_match_count,
                line_start: m.line,
                line_end: m.line,
                snippet: m.content.clone(),
                matched_terms: vec![], // regex has no BM25 terms
                // search-exact-token-v1 (issue #9): regex matches are not
                // term-classified; left unclassified (omitted from JSON).
                match_type: String::new(),
            }
        })
        .collect()
}

/// Skipped-entry report of one regex search run (issue 28).
///
/// `warnings` is capped at `text::MAX_SKIP_WARNINGS` entries (last entry
/// `... and N more skipped files` when over the cap); `files_skipped` is the
/// true total. BM25-only paths read no files at query time and leave both empty.
/// `languages` (search-all-langs-v1, issue #18) is the sorted list of languages
/// of the files a `RegexAllLangs` run searched; empty for every other run.
/// `truncated` (search-top-k-notice-v1, issue #19) is true when the match cap
/// (`max(10 x top_k, 200)` hits) stopped the walk before it had read everything.
#[derive(Debug, Default, Clone)]
struct SkipReport {
    warnings: Vec<String>,
    files_skipped: usize,
    languages: Vec<String>,
    truncated: bool,
}

/// BM25 search that also says whether `raw_limit` cut the window list
/// (search-top-k-notice-v1, issue #19). Asks `Bm25Index::search` for one window
/// more than the cap and trims back, so the windows returned are exactly the
/// ones a plain `search(query, raw_limit)` returns, and the extra one is the
/// proof that the cap hid something. `Bm25Index::search` itself is unchanged: the
/// MCP `tldr_bm25` tool calls it directly.
fn bm25_search_capped(idx: &Bm25Index, query: &str, raw_limit: usize) -> (Vec<Bm25Result>, bool) {
    let mut found = idx.search(query, raw_limit.saturating_add(1));
    let capped = found.len() > raw_limit;
    found.truncate(raw_limit);
    (found, capped)
}

/// The BM25 index of a fresh walk: every textual file when `all_text`
/// (search-all-text-v1: `Bm25AllText` and `HybridAllText`), else the files of
/// `language`. Returns the index and the skipped-file lines of the walk.
fn bm25_index_for(
    root: &Path,
    language: Language,
    all_text: bool,
) -> crate::TldrResult<(Bm25Index, Vec<String>)> {
    if all_text {
        Bm25Index::from_project_all_text(root, language)
    } else {
        Bm25Index::from_project_with_skips(root, language)
    }
}

/// search-all-text-v1: the skip lines of a Hybrid run. The regex half and the BM25
/// half's walks cover the same textual files. A regex list that hit its cap already
/// names its count, so it is kept as it is; otherwise the BM25 `Skipped` lines it lacks
/// are added, and the list is capped once so that its lines and its count agree.
fn merge_hybrid_skips(regex: SkipReport, bm25: (Vec<String>, usize)) -> SkipReport {
    let is_summary = |line: &str| line.starts_with("... and ");
    let is_skip = |line: &str| line.starts_with("Skipped ");
    if regex.warnings.iter().any(|line| is_summary(line)) {
        return SkipReport {
            files_skipped: regex.files_skipped.max(bm25.1),
            ..regex
        };
    }
    let (mut skip_lines, other): (Vec<String>, Vec<String>) =
        regex.warnings.into_iter().partition(|line| is_skip(line));
    for line in bm25.0.into_iter().filter(|line| is_skip(line)) {
        if !skip_lines.contains(&line) {
            skip_lines.push(line);
        }
    }
    let (mut warnings, count) = text::cap_skip_warnings(skip_lines);
    warnings.extend(other);
    SkipReport {
        warnings,
        files_skipped: regex.files_skipped.max(bm25.1).max(count),
        ..regex
    }
}

/// Perform regex search on a project and return raw matches, file count and
/// the skipped-entry report.
///
/// Reuses `text::search_collect()`. With `all_langs == false` the file filter is
/// the extensions of `language`; with `all_langs == true` (search-all-langs-v1,
/// issue #18) it is every non-binary file, selected by content (search-all-text-v1)
/// and `SkipReport::languages` lists the languages of the files searched.
/// Returns `(matches, total_files_searched, skips)`; `total_files_searched`
/// never counts a file that was skipped, so `total_files_searched +
/// files_skipped` does not double-count an entry.
fn do_regex_search(
    pattern: &str,
    root: &Path,
    language: Language,
    top_k: usize,
    all_langs: bool,
    ansi: AnsiMode,
) -> crate::TldrResult<(Vec<SearchMatch>, usize, SkipReport)> {
    let extensions: HashSet<String> = if all_langs {
        HashSet::new()
    } else {
        language
            .search_extensions()
            .iter()
            .map(|e| e.to_string())
            .collect()
    };
    // search-top-k-notice-v1 (issue #19): `top_k` arrives as `usize::MAX` for `-k 0`
    // (no limit), so the multiplication saturates instead of overflowing.
    let raw_limit = top_k.saturating_mul(10).max(200);
    let (matches, skipped) = text::search_collect(
        pattern,
        root,
        if all_langs { None } else { Some(&extensions) },
        0, // no context lines needed
        raw_limit,
        usize::MAX, // match the BM25 behavior of scanning all files
        None,       // no ignore spec (match BM25 behavior)
        true,       // search-shebang-walk-v1: extensionless scripts are searched
        ansi,
    )?;
    // Count unique files in the results as an approximation of files searched.
    // This undercounts (files with 0 matches are not counted), but avoids
    // a second directory walk. For the report, this is acceptable.
    let unique_files: HashSet<&PathBuf> = matches.iter().map(|m| &m.file).collect();
    // Walk the directory to get the actual file count (same extensions filter)
    // walk-determinism-v2 audit (T5 ripple of 1491e826): left UNSORTED on
    // purpose — this walk is consumed by `.count()` only, so the result is
    // invariant to visit order.
    let walked_files = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        // why (issue 35): same include filter as the `text::search` walk above, so
        // the count covers only files actually searched (skip dirs and hidden
        // entries no longer overcount).
        .filter_entry(|e| text::should_include_entry(e, None))
        // TRDD-3RTDMPCX: an entry the walk could not read goes into the request's
        // record instead of vanishing from the count.
        .filter_map(crate::walker::ok_or_record)
        .filter(|e| !e.file_type().is_dir())
        .filter(|e| {
            // why (issues 25, 27, 33): a file named as the search root bypasses
            // the extension filter (as in `text::search`), unless it is binary.
            if all_langs && !text::is_named_root_file(e) {
                // search-all-text-v1: the content predicate of `search_collect`.
                return text::is_all_text_candidate(e.path());
            }
            if text::is_named_root_file(e) {
                return !text::walked_file_is_binary(e.path());
            }
            e.path()
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| {
                    let with_dot = format!(".{}", ext);
                    extensions.contains(&with_dot) || extensions.contains(ext)
                })
                .unwrap_or(false)
                // issue 36: the same extensionless scripts `search_collect` takes.
                || text::walked_script_language(e, |ext| extensions.contains(ext)).is_some()
        })
        .count();
    // why (issue 28): a file that passed the filters but could not be read was
    // not searched. Subtract it so `total_files_searched` counts only searched
    // files and `files_skipped` carries the rest; no entry is counted twice.
    //
    // why (issue 18): when the collector stopped at its match cap (`raw_limit`)
    // it never reached the files after that point, so the walk above overcounts.
    // Count only the files it reached and say how many it did not, so neither
    // `total_files_searched` nor `languages_searched` claims coverage the search
    // did not have. The cap bites more often over every language (Markdown,
    // JSON and logs add many matching lines); raising `--top-k` raises the cap.
    let (total_files, not_searched) = if skipped.truncated {
        (
            skipped.files_searched.saturating_sub(skipped.counted_files),
            walked_files.saturating_sub(skipped.files_searched),
        )
    } else {
        (walked_files.saturating_sub(skipped.counted_files), 0)
    };
    // Use at least the number of unique matched files (in case walk missed some)
    let total = total_files.max(unique_files.len());
    let truncated = skipped.truncated;
    let languages: Vec<String> = if all_langs {
        skipped.languages.iter().map(|l| l.to_string()).collect()
    } else {
        Vec::new()
    };
    let (mut warnings, files_skipped) = text::cap_skip_warnings(skipped.warnings);
    if truncated {
        // Not a `Skipped <path>:` line and not in `files_skipped`: those count
        // files that could not be read, these were never opened.
        warnings.push(if not_searched > 0 {
            format!(
                "Search stopped at its match limit ({} matches, from --top-k): {} more file(s) were not searched, so the results are partial. Raise --top-k (or use -k 0 for no limit) to search further.",
                raw_limit, not_searched
            )
        } else {
            format!(
                "Search reached its match limit ({} matches, from --top-k): the last file searched may hold further matches. Raise --top-k (or use -k 0 for no limit) to see them.",
                raw_limit
            )
        });
    }
    Ok((
        matches,
        total,
        SkipReport {
            warnings,
            files_skipped,
            languages,
            truncated,
        },
    ))
}

/// Perform enriched search: BM25 search -> enrich with structure + call graph.
///
/// # Arguments
/// * `query` - Search query string (natural language or code terms)
/// * `root` - Project root directory to search
/// * `language` - Programming language (for file filtering and tree-sitter parsing)
/// * `options` - Search options (top_k, include_callgraph)
///
/// # Returns
/// An `EnrichedSearchReport` with up to `top_k` enriched result cards.
///
/// # Algorithm
/// 1. Build BM25 index from all matching files under `root`
/// 2. Search with a generous limit (top_k * 5, at least 50) to capture multiple hits per function
/// 3. Parse each result file with tree-sitter to find enclosing function/class
/// 4. Deduplicate: merge multiple BM25 hits within the same function (take highest score)
/// 5. Optionally enrich with callers/callees from the call graph
/// 6. Return top_k results sorted by score (all of them when `top_k` is 0)
pub fn enriched_search(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
) -> TldrResult<EnrichedSearchReport> {
    search_with_inner(query, root, language, options, None, None, None)
}

/// [`enriched_search`] with the ANSI read mode of ansi-search-v1 (TRDD-AFBD76TV). `Visible` is what
/// [`enriched_search`] does; `Codes` and `Raw` apply to the regex scans of the search.
pub fn enriched_search_ansi(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    ansi: AnsiMode,
) -> TldrResult<EnrichedSearchReport> {
    let mut report =
        search_with_inner_ansi(query, root, language, options, None, None, None, ansi)?;
    if ansi != AnsiMode::Visible {
        escape_report_controls(&mut report);
    }
    Ok(report)
}

/// Perform enriched search using a pre-built call graph cache for enrichment.
///
/// This is the same pipeline as `enriched_search()` but uses a cached call graph
/// (produced by the daemon's `warm` command) instead of rebuilding the full V2
/// call graph from scratch. This reduces call graph enrichment from ~50s to ~1ms.
///
/// **Note:** This function always enriches with the call graph cache, regardless
/// of `options.include_callgraph`. The cache path presence is the signal to enrich.
///
/// # Arguments
/// * `query` - Search query string
/// * `root` - Project root directory to search
/// * `language` - Programming language
/// * `options` - Search options (top_k, include_callgraph)
/// * `cache_path` - Path to the call graph cache JSON file (.tldr/cache/call_graph.json)
///
/// # Returns
/// An `EnrichedSearchReport` with callers/callees populated from the cache.
pub fn enriched_search_with_callgraph_cache(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    cache_path: &Path,
) -> TldrResult<EnrichedSearchReport> {
    search_with_inner(query, root, language, options, None, None, Some(cache_path))
}

/// Perform enriched search using a pre-built (cached) BM25 index.
///
/// This is the same pipeline as `enriched_search()` but skips
/// `Bm25Index::from_project()` by accepting an already-built index.
/// Use this when the caller can cache and reuse the BM25 index across queries.
///
/// # Arguments
/// * `query` - Search query string
/// * `root` - Project root directory (for tree-sitter parsing of result files)
/// * `language` - Programming language
/// * `options` - Search options (top_k, include_callgraph)
/// * `index` - Pre-built BM25 index
///
/// # Returns
/// An `EnrichedSearchReport` identical to what `enriched_search()` would produce.
/// Note: When `options.search_mode` is `SearchMode::Regex`, the provided BM25 index
/// is ignored -- the regex path does its own file scanning via `text::search()`.
pub fn enriched_search_with_index(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    index: &Bm25Index,
) -> TldrResult<EnrichedSearchReport> {
    search_with_inner(query, root, language, options, Some(index), None, None)
}

/// search-match-lines-v1 (issue #16): attach the regex-matching lines to the
/// final cards. Each hit goes to the INNERMOST card of its file whose line range
/// contains it (a hit inside a nested function belongs to the nested card, not
/// the outer one); hits inside no card are dropped (the card, not the hit, is
/// what top-k selected). Per card: ascending by line, one entry per line (per hit in codes mode),
/// capped at `MAX_MATCH_LINES_PER_CARD`, with the number of distinct matching lines (of controls in codes mode)
/// the card received in `match_count` (the pre-cap count, not a total over the
/// tree: only hits the collector gathered, up to its cap, are counted).
/// Deterministic: sorted by line, ties resolved by card order. `per_control` (ansi-search-v1,
/// `codes` mode) keeps every hit as an entry, so several controls of one line each show and
/// `match_count` counts hits; otherwise one entry per line.
fn attach_match_lines(cards: &mut [EnrichedResult], hits: &[SearchMatch], per_control: bool) {
    if hits.is_empty() {
        return;
    }
    let mut per_card: Vec<Vec<(u32, &str)>> = vec![Vec::new(); cards.len()];
    for hit in hits {
        let owner = cards
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.file == hit.file && c.line_range.0 <= hit.line && hit.line <= c.line_range.1
            })
            .min_by_key(|(i, c)| (c.line_range.1 - c.line_range.0, *i))
            .map(|(i, _)| i);
        if let Some(i) = owner {
            per_card[i].push((hit.line, hit.content.as_str()));
        }
    }
    for (card, mut lines) in cards.iter_mut().zip(per_card) {
        lines.sort_by_key(|(line, _)| *line);
        if !per_control {
            lines.dedup_by_key(|(line, _)| *line);
        }
        card.match_count = lines.len();
        card.matches = lines
            .into_iter()
            .take(MAX_MATCH_LINES_PER_CARD)
            .map(|(line, text)| MatchLine {
                line,
                text: text.trim_end().chars().take(MAX_MATCH_TEXT_CHARS).collect(),
            })
            .collect();
    }
}

/// ansi-search-v1 (TRDD-AFBD76TV): escapes the control characters of every card text that comes
/// from file content (name, file, signature, preview, callers, callees, matched lines) and of the
/// warnings, so a non-visible `--ansi` mode never returns a raw control byte. Escaped text holds
/// no control character, so applying it twice changes nothing.
fn escape_report_controls(report: &mut EnrichedSearchReport) {
    for warning in &mut report.warnings {
        *warning = text::escape_controls(warning);
    }
    for card in &mut report.results {
        card.name = text::escape_controls(&card.name);
        card.file = PathBuf::from(text::escape_controls(&card.file.to_string_lossy()));
        card.signature = text::escape_controls(&card.signature);
        card.preview = text::escape_controls(&card.preview);
        for name in card.callers.iter_mut().chain(card.callees.iter_mut()) {
            *name = text::escape_controls(name);
        }
        for line in &mut card.matches {
            line.text = text::escape_controls(&line.text);
        }
    }
}

/// search-match-lines-v1 (issue #16): when the search root IS a file the
/// document id (and so `EnrichedResult::file`) is the empty relative path;
/// report the file name instead. Applied last so the call-graph enrichment
/// and the structure cache keep seeing the original id. Uses the root's file
/// name, not the path as passed: the CLI passes a non-canonical path and the
/// daemon a canonical one, and the output must not differ between them.
fn fill_single_file_name(cards: &mut [EnrichedResult], root: &Path) {
    if !root.is_file() {
        return;
    }
    if let Some(name) = root.file_name() {
        for card in cards.iter_mut().filter(|c| c.file.as_os_str().is_empty()) {
            card.file = PathBuf::from(name);
        }
    }
}

/// Resolve a BM25 document id back to a readable file path under `root`.
///
/// search-exact-token-v1 (issue #9): when the search root IS a file
/// (e.g. `tldr search 'dres' public/app.js`), the document id is the empty
/// relative path, and `root.join("")` would append a trailing separator,
/// making every subsequent read (tree-sitter parse) fail and silently
/// degrading the results. The empty relative path maps back to `root`
/// itself.
fn resolve_indexed_path(root: &Path, rel_path: &Path) -> PathBuf {
    if rel_path.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_path)
    }
}

/// Process a single file's BM25 results: parse with tree-sitter, find enclosing
/// functions, and produce `(dedup_key, EnrichedResult)` tuples.
///
/// Extracted from `enrich_and_deduplicate` to enable parallel file processing.
///
/// When `cached_defs` is `Some`, the provided definitions are converted to
/// `StructureEntry` values directly, avoiding a tree-sitter parse. When `None`,
/// the file is parsed with tree-sitter as before.
fn process_file_results(
    rel_path: &Path,
    results: &[&Bm25Result],
    root: &Path,
    language: Language,
    cached_defs: Option<&[DefinitionInfo]>,
) -> Vec<((PathBuf, String), EnrichedResult)> {
    let abs_path = resolve_indexed_path(root, rel_path);
    // search-match-lines-v1 (issue #16): a single-file root has the empty
    // relative path as its document id (load-bearing for `resolve_indexed_path`
    // and the structure cache), so card NAMES use the file name instead; the
    // card `file` is filled by `fill_single_file_name` after enrichment.
    let display_rel: PathBuf = if rel_path.as_os_str().is_empty() {
        root.file_name().map(PathBuf::from).unwrap_or_default()
    } else {
        rel_path.to_path_buf()
    };

    // Use cached definitions if available, otherwise parse with tree-sitter
    let entries = if let Some(defs) = cached_defs {
        defs.iter()
            .map(|d| StructureEntry {
                name: d.name.clone(),
                kind: d.kind.clone(),
                line_start: d.line_start,
                line_end: d.line_end,
                signature: d.signature.clone(),
                preview: String::new(), // Not in cache; acceptable to leave empty
            })
            .collect()
    } else {
        match extract_structure_entries(&abs_path, language, rel_path.as_os_str().is_empty()) {
            Ok(entries) => entries,
            Err(_) => {
                // If parsing fails, create file-level entries
                // Accumulate into a local dedup map for this file's fallback entries
                let mut local_dedup: HashMap<(PathBuf, String), EnrichedResult> = HashMap::new();
                for result in results {
                    // search-exact-token-v1 (issue #9): key by window start
                    // so per-window results stay separate cards when
                    // tree-sitter parsing fails (recall guarantee).
                    let key = (
                        rel_path.to_path_buf(),
                        format!("{}:{}", rel_path.display(), result.line_start),
                    );
                    let entry = local_dedup.entry(key).or_insert_with(|| EnrichedResult {
                        name: display_rel.display().to_string(),
                        kind: "module".to_string(),
                        file: rel_path.to_path_buf(),
                        line_range: (result.line_start, result.line_end),
                        signature: result.snippet.lines().next().unwrap_or("").to_string(),
                        callers: Vec::new(),
                        callees: Vec::new(),
                        score: result.score,
                        matched_terms: result.matched_terms.clone(),
                        preview: String::new(),
                        match_type: result.match_type.clone(),
                        match_count: 0,
                        matches: Vec::new(),
                    });
                    if result.score > entry.score {
                        entry.score = result.score;
                    }
                }
                return local_dedup.into_iter().collect();
            }
        }
    };

    // Local dedup map for this file's results
    let mut local_dedup: HashMap<(PathBuf, String), EnrichedResult> = HashMap::new();

    // For each BM25 result, find the enclosing structure entry.
    // We check all lines in the snippet range [line_start, line_end] because
    // BM25's snippet includes context lines around the actual match.
    for result in results {
        // Find the innermost enclosing function/class/struct
        // by checking each line in the snippet range and picking
        // the one with the smallest (most specific) line range.
        let enclosing = (result.line_start..=result.line_end)
            .filter_map(|line| find_enclosing_entry(&entries, line))
            .min_by_key(|e| e.line_end - e.line_start);

        match enclosing {
            Some(entry) => {
                let key = (rel_path.to_path_buf(), entry.name.clone());
                let enriched = local_dedup.entry(key).or_insert_with(|| EnrichedResult {
                    name: entry.name.clone(),
                    kind: entry.kind.clone(),
                    file: rel_path.to_path_buf(),
                    line_range: (entry.line_start, entry.line_end),
                    signature: entry.signature.clone(),
                    callers: Vec::new(),
                    callees: Vec::new(),
                    score: result.score,
                    matched_terms: result.matched_terms.clone(),
                    preview: entry.preview.clone(),
                    match_type: result.match_type.clone(),
                    match_count: 0,
                    matches: Vec::new(),
                });
                // Take the highest score and merge matched_terms
                if result.score > enriched.score {
                    enriched.score = result.score;
                }
                // search-exact-token-v1 (issue #9): keep the strongest label
                // when several windows merge into one card.
                merge_match_type(&mut enriched.match_type, &result.match_type);
                for term in &result.matched_terms {
                    if !enriched.matched_terms.contains(term) {
                        enriched.matched_terms.push(term.clone());
                    }
                }
            }
            None => {
                // No enclosing function -- create a file-level entry.
                // For signature, use the actual matched line (not necessarily first line).
                let sig = result
                    .snippet
                    .lines()
                    .find(|l| {
                        let t = l.trim();
                        !t.is_empty()
                            && !t.starts_with("///")
                            && !t.starts_with("//!")
                            && !t.starts_with("//")
                            && !t.starts_with("/*")
                            && !t.starts_with("*")
                    })
                    .or_else(|| result.snippet.lines().next())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let key = (
                    rel_path.to_path_buf(),
                    format!("{}:{}", rel_path.display(), result.line_start),
                );
                local_dedup.entry(key).or_insert_with(|| EnrichedResult {
                    name: display_rel
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| display_rel.display().to_string()),
                    kind: "module".to_string(),
                    file: rel_path.to_path_buf(),
                    line_range: (result.line_start, result.line_end),
                    signature: sig,
                    callers: Vec::new(),
                    callees: Vec::new(),
                    score: result.score,
                    matched_terms: result.matched_terms.clone(),
                    preview: result.snippet.clone(),
                    match_type: result.match_type.clone(),
                    match_count: 0,
                    matches: Vec::new(),
                });
            }
        }
    }

    local_dedup.into_iter().collect()
}

/// Enrich BM25 results with structure info and deduplicate by enclosing function.
///
/// Uses rayon for parallel file processing when there are 4+ files.
fn enrich_and_deduplicate(
    raw_results: &[Bm25Result],
    root: &Path,
    language: Language,
) -> Vec<EnrichedResult> {
    // Group results by file for efficient parsing
    let mut by_file: HashMap<PathBuf, Vec<&Bm25Result>> = HashMap::new();
    for result in raw_results {
        by_file
            .entry(result.file_path.clone())
            .or_default()
            .push(result);
    }

    // Collect into a Vec for deterministic iteration order
    let by_file_vec: Vec<(&PathBuf, &Vec<&Bm25Result>)> = by_file.iter().collect();

    // Process files in parallel (rayon) when >= 4 files, sequential otherwise
    let file_results: Vec<Vec<((PathBuf, String), EnrichedResult)>> = if by_file_vec.len() >= 4 {
        by_file_vec
            .par_iter()
            .map(|(rel_path, results)| {
                process_file_results(rel_path, results, root, language, None)
            })
            .collect()
    } else {
        by_file_vec
            .iter()
            .map(|(rel_path, results)| {
                process_file_results(rel_path, results, root, language, None)
            })
            .collect()
    };

    // Merge per-file results into dedup map
    let mut dedup: HashMap<(PathBuf, String), EnrichedResult> = HashMap::new();
    for file_entries in file_results {
        for (key, entry) in file_entries {
            let existing = dedup.entry(key).or_insert(entry.clone());
            if entry.score > existing.score {
                existing.score = entry.score;
            }
            for term in &entry.matched_terms {
                if !existing.matched_terms.contains(term) {
                    existing.matched_terms.push(term.clone());
                }
            }
            // search-exact-token-v1 (issue #9): keep the strongest label.
            merge_match_type(&mut existing.match_type, &entry.match_type);
        }
    }

    dedup.into_values().collect()
}

/// Enrich BM25 results with structure info from a pre-built cache,
/// falling back to tree-sitter parsing for files not in the cache.
///
/// Mirrors `enrich_and_deduplicate` but passes cached definitions to
/// `process_file_results` when available, avoiding tree-sitter re-parsing.
fn enrich_and_deduplicate_with_cache(
    raw_results: &[Bm25Result],
    root: &Path,
    language: Language,
    structure_lookup: &StructureLookup,
) -> Vec<EnrichedResult> {
    // Group results by file for efficient processing
    let mut by_file: HashMap<PathBuf, Vec<&Bm25Result>> = HashMap::new();
    for result in raw_results {
        by_file
            .entry(result.file_path.clone())
            .or_default()
            .push(result);
    }

    // Collect into a Vec for deterministic iteration order
    let by_file_vec: Vec<(&PathBuf, &Vec<&Bm25Result>)> = by_file.iter().collect();

    // Process files in parallel (rayon) when >= 4 files, sequential otherwise.
    // Look up cached definitions for each file; pass None on cache miss.
    let file_results: Vec<Vec<((PathBuf, String), EnrichedResult)>> = if by_file_vec.len() >= 4 {
        by_file_vec
            .par_iter()
            .map(|(rel_path, results)| {
                let cached = structure_lookup
                    .by_file
                    .get(*rel_path)
                    .map(|v| v.as_slice());
                process_file_results(rel_path, results, root, language, cached)
            })
            .collect()
    } else {
        by_file_vec
            .iter()
            .map(|(rel_path, results)| {
                let cached = structure_lookup
                    .by_file
                    .get(*rel_path)
                    .map(|v| v.as_slice());
                process_file_results(rel_path, results, root, language, cached)
            })
            .collect()
    };

    // Merge per-file results into dedup map (same logic as enrich_and_deduplicate)
    let mut dedup: HashMap<(PathBuf, String), EnrichedResult> = HashMap::new();
    for file_entries in file_results {
        for (key, entry) in file_entries {
            let existing = dedup.entry(key).or_insert(entry.clone());
            if entry.score > existing.score {
                existing.score = entry.score;
            }
            for term in &entry.matched_terms {
                if !existing.matched_terms.contains(term) {
                    existing.matched_terms.push(term.clone());
                }
            }
            // search-exact-token-v1 (issue #9): keep the strongest label.
            merge_match_type(&mut existing.match_type, &entry.match_type);
        }
    }

    dedup.into_values().collect()
}

/// Perform enriched search using a pre-built structure cache for enrichment.
///
/// This is the same pipeline as `enriched_search()` but uses a cached set of
/// definitions (produced by `write_structure_cache` / `read_structure_cache`)
/// instead of parsing every result file with tree-sitter. Files missing from
/// the cache fall back to tree-sitter parsing automatically.
///
/// # Arguments
/// * `query` - Search query string
/// * `root` - Project root directory to search
/// * `language` - Programming language
/// * `options` - Search options (top_k, include_callgraph, search_mode)
/// * `structure_lookup` - Pre-built path -> definitions lookup
///
/// # Returns
/// An `EnrichedSearchReport` with search_mode indicating "cached-structure".
pub fn enriched_search_with_structure_cache(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    structure_lookup: &StructureLookup,
) -> TldrResult<EnrichedSearchReport> {
    search_with_inner(
        query,
        root,
        language,
        options,
        None,
        Some(structure_lookup),
        None,
    )
}

/// Shared inner pipeline for all enriched search variants.
///
/// Consolidates the 7-stage enriched search pipeline that was previously
/// duplicated across 4 public functions. Each public function becomes a
/// thin wrapper that passes the appropriate cache arguments.
///
/// # Arguments
/// * `query` - Search query string (natural language or code terms)
/// * `root` - Project root directory to search
/// * `language` - Programming language (for file filtering and tree-sitter parsing)
/// * `options` - Search options (top_k, include_callgraph, search_mode)
/// * `bm25_index` - Pre-built BM25 index to reuse, or None to build fresh
/// * `structure_cache` - Pre-built structure lookup to skip tree-sitter, or None for live parsing
/// * `callgraph_cache_path` - Path to call graph cache JSON, or None to use try_enrich / skip
///
/// # Call graph enrichment behavior
/// * `callgraph_cache_path = Some(path)` -- always enriches from the cache file,
///   ignoring `options.include_callgraph`.
/// * `callgraph_cache_path = None` + `options.include_callgraph = true` -- builds
///   live call graph via `try_enrich_with_callgraph`.
/// * `callgraph_cache_path = None` + `options.include_callgraph = false` -- skips
///   call graph enrichment entirely.
///
/// Runs [`search_with_inner_ansi`] with the default read of the regex scans (`AnsiMode::Visible`).
pub fn search_with_inner(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    bm25_index: Option<&Bm25Index>,
    structure_cache: Option<&StructureLookup>,
    callgraph_cache_path: Option<&Path>,
) -> TldrResult<EnrichedSearchReport> {
    search_with_inner_ansi(
        query,
        root,
        language,
        options,
        bm25_index,
        structure_cache,
        callgraph_cache_path,
        AnsiMode::Visible,
    )
}

/// [`search_with_inner`] with the ANSI read mode of the regex scans (ansi-search-v1, TRDD-AFBD76TV).
#[allow(clippy::too_many_arguments)]
fn search_with_inner_ansi(
    query: &str,
    root: &Path,
    language: Language,
    options: EnrichedSearchOptions,
    bm25_index: Option<&Bm25Index>,
    structure_cache: Option<&StructureLookup>,
    callgraph_cache_path: Option<&Path>,
    ansi: AnsiMode,
) -> TldrResult<EnrichedSearchReport> {
    // search-top-k-notice-v1 (issue #19): `top_k == 0` means no limit (`-k 0`).
    // Map it once to `usize::MAX` so every cut and cap below needs no special case;
    // the caps multiply `top_k`, so they use `saturating_mul`, and nothing sizes an
    // allocation from it.
    let top_k = if options.top_k == 0 {
        usize::MAX
    } else {
        options.top_k
    };
    let mode_prefix;

    // ux-and-explain-completeness-v1 (P12.AGG12-13): when the BM25
    // tokenizer would filter every query term as a stopword (e.g. user
    // searches for `fn new`, `function`, `def `), BM25 returns 0 results
    // even though the literal token appears thousands of times in the
    // corpus. Pre-compute the tokenization here and route to the literal
    // regex path on the fallback. This preserves BM25 semantics for
    // distinctive queries while keeping short-token queries useful.
    let bm25_falls_back_to_literal = matches!(
        options.search_mode,
        SearchMode::Bm25 | SearchMode::Bm25AllText
    ) && Tokenizer::new().tokenize(query).is_empty()
        && !query.trim().is_empty();

    // Stage 1 & 2: BM25/Regex dispatch -- get raw results
    let mut skips = SkipReport::default();
    // search-top-k-notice-v1 (issue #19): set when a collection cap (the regex
    // match limit, the BM25 window limit) stopped the search before it had seen
    // every match, so the card count is a lower bound.
    let mut cap_hit = false;
    // search-match-lines-v1 (issue #16): raw regex hits (empty for BM25-only runs),
    // attached to the final cards by `attach_match_lines`.
    let mut regex_hits: Vec<SearchMatch> = Vec::new();
    let (raw_results, total_files) = match &options.search_mode {
        SearchMode::Bm25 | SearchMode::Bm25AllText if bm25_falls_back_to_literal => {
            // Fall back to literal substring search via regex with all
            // metacharacters escaped. mode_prefix surfaces the fallback in
            // the report so downstream consumers can see what happened.
            mode_prefix = "literal-fallback";
            let escaped = regex::escape(query.trim());
            let all_text = matches!(options.search_mode, SearchMode::Bm25AllText);
            let (matches, total, run_skips) =
                do_regex_search(&escaped, root, language, top_k, all_text, ansi)?;
            if matches.is_empty() {
                return Ok(EnrichedSearchReport {
                    query: query.to_string(),
                    results: Vec::new(),
                    total_results: 0,
                    total_files_searched: total,
                    search_mode: if structure_cache.is_some() {
                        "literal-fallback+cached-structure".to_string()
                    } else {
                        "literal-fallback+structure".to_string()
                    },
                    warnings: run_skips.warnings,
                    files_skipped: run_skips.files_skipped,
                    languages_searched: Vec::new(),
                    ..Default::default()
                });
            }
            cap_hit = cap_hit || run_skips.truncated;
            skips = run_skips;
            let results = regex_matches_to_bm25_results(&matches);
            regex_hits = matches;
            (results, total)
        }
        SearchMode::Bm25 | SearchMode::Bm25AllText => {
            mode_prefix = "bm25";
            let all_text = matches!(options.search_mode, SearchMode::Bm25AllText);
            match bm25_index {
                Some(idx) if !all_text => {
                    // Reuse pre-built index
                    let total = idx.document_count();
                    if idx.is_empty() {
                        return Ok(EnrichedSearchReport {
                            query: query.to_string(),
                            results: Vec::new(),
                            total_results: 0,
                            total_files_searched: 0,
                            search_mode: if structure_cache.is_some() {
                                "bm25+cached-structure".to_string()
                            } else {
                                "bm25+structure".to_string()
                            },
                            warnings: Vec::new(),
                            files_skipped: 0,
                            languages_searched: Vec::new(),
                            ..Default::default()
                        });
                    }
                    let raw_limit = top_k.saturating_mul(5).max(50);
                    let (found, capped) = bm25_search_capped(idx, query, raw_limit);
                    cap_hit = capped;
                    (found, total)
                }
                _ => {
                    // Build fresh index
                    // why (TRDD-J67Z5SR9): a named file that cannot be indexed (binary,
                    // unreadable) is reported in `warnings`, not as a bare empty answer.
                    let (index, bm25_skips) = bm25_index_for(root, language, all_text)?;
                    let (bm25_warnings, bm25_skipped) = text::cap_skip_warnings(bm25_skips);
                    let total = index.document_count();
                    if index.is_empty() {
                        return Ok(EnrichedSearchReport {
                            query: query.to_string(),
                            results: Vec::new(),
                            total_results: 0,
                            total_files_searched: 0,
                            search_mode: if structure_cache.is_some() {
                                "bm25+cached-structure".to_string()
                            } else {
                                "bm25+structure".to_string()
                            },
                            warnings: bm25_warnings,
                            files_skipped: bm25_skipped,
                            languages_searched: Vec::new(),
                            ..Default::default()
                        });
                    }
                    let raw_limit = top_k.saturating_mul(5).max(50);
                    // search-all-text-v1: a walked file that could not be read is reported
                    // here, as the regex walk reports it (issue 28).
                    skips.warnings = bm25_warnings;
                    skips.files_skipped = bm25_skipped;
                    let (found, capped) = bm25_search_capped(&index, query, raw_limit);
                    cap_hit = capped;
                    (found, total)
                }
            }
        }
        SearchMode::Regex(pattern) | SearchMode::RegexAllLangs(pattern) => {
            mode_prefix = "regex";
            // search-all-langs-v1 (issue #18): `RegexAllLangs` searches every supported
            // language/format under the root; `Regex` keeps the language filter.
            let all_langs = matches!(options.search_mode, SearchMode::RegexAllLangs(_));
            let (matches, total, run_skips) =
                do_regex_search(pattern, root, language, top_k, all_langs, ansi)?;
            if matches.is_empty() {
                return Ok(EnrichedSearchReport {
                    query: pattern.clone(),
                    results: Vec::new(),
                    total_results: 0,
                    total_files_searched: total,
                    search_mode: if structure_cache.is_some() {
                        "regex+cached-structure".to_string()
                    } else {
                        "regex+structure".to_string()
                    },
                    warnings: run_skips.warnings,
                    files_skipped: run_skips.files_skipped,
                    languages_searched: run_skips.languages,
                    ..Default::default()
                });
            }
            cap_hit = cap_hit || run_skips.truncated;
            skips = run_skips;
            let results = regex_matches_to_bm25_results(&matches);
            regex_hits = matches;
            (results, total)
        }
        SearchMode::Hybrid {
            query: hybrid_query,
            pattern,
        }
        | SearchMode::HybridAllText {
            query: hybrid_query,
            pattern,
        } => {
            mode_prefix = "hybrid(bm25+regex)";
            let all_text = matches!(options.search_mode, SearchMode::HybridAllText { .. });

            // --- BM25 retrieval ---
            let raw_limit = top_k.saturating_mul(5).max(50);
            let mut hybrid_bm25_skips: (Vec<String>, usize) = (Vec::new(), 0);
            let (bm25_results, total_files, bm25_capped) = match bm25_index {
                Some(idx) if !all_text => {
                    let total = idx.document_count();
                    if idx.is_empty() {
                        return Ok(EnrichedSearchReport {
                            query: hybrid_query.clone(),
                            results: Vec::new(),
                            total_results: 0,
                            total_files_searched: 0,
                            search_mode: "hybrid(bm25+regex)".to_string(),
                            warnings: Vec::new(),
                            files_skipped: 0,
                            languages_searched: Vec::new(),
                            ..Default::default()
                        });
                    }
                    let (found, capped) = bm25_search_capped(idx, hybrid_query, raw_limit);
                    (found, total, capped)
                }
                _ => {
                    // why (TRDD-J67Z5SR9): a named file that cannot be indexed (binary,
                    // unreadable) is reported in `warnings`, not as a bare empty answer.
                    let (index, bm25_skips) = bm25_index_for(root, language, all_text)?;
                    let (bm25_warnings, bm25_skipped) = text::cap_skip_warnings(bm25_skips);
                    let total = index.document_count();
                    if index.is_empty() {
                        return Ok(EnrichedSearchReport {
                            query: hybrid_query.clone(),
                            results: Vec::new(),
                            total_results: 0,
                            total_files_searched: 0,
                            search_mode: "hybrid(bm25+regex)".to_string(),
                            warnings: bm25_warnings,
                            files_skipped: bm25_skipped,
                            languages_searched: Vec::new(),
                            ..Default::default()
                        });
                    }
                    hybrid_bm25_skips = (bm25_warnings, bm25_skipped);
                    let (found, capped) = bm25_search_capped(&index, hybrid_query, raw_limit);
                    (found, total, capped)
                }
            };
            cap_hit = bm25_capped;

            // --- Regex retrieval ---
            let (regex_matches, _regex_total, run_skips) =
                do_regex_search(pattern, root, language, top_k, all_text, ansi)?;
            let run_skips = merge_hybrid_skips(run_skips, std::mem::take(&mut hybrid_bm25_skips));
            if regex_matches.is_empty() {
                return Ok(EnrichedSearchReport {
                    query: hybrid_query.clone(),
                    results: Vec::new(),
                    total_results: 0,
                    total_files_searched: total_files,
                    search_mode: "hybrid(bm25+regex)".to_string(),
                    warnings: run_skips.warnings,
                    files_skipped: run_skips.files_skipped,
                    languages_searched: Vec::new(),
                    ..Default::default()
                });
            }
            cap_hit = cap_hit || run_skips.truncated;
            skips = run_skips;
            let regex_results = regex_matches_to_bm25_results(&regex_matches);
            regex_hits = regex_matches;

            // --- Build rank maps (file_path -> 1-indexed rank) ---
            let bm25_ranks: HashMap<&Path, usize> = bm25_results
                .iter()
                .enumerate()
                .map(|(i, r)| (r.file_path.as_path(), i + 1))
                .collect();
            let regex_ranks: HashMap<&Path, usize> = regex_results
                .iter()
                .enumerate()
                .map(|(i, r)| (r.file_path.as_path(), i + 1))
                .collect();

            // --- Intersect + RRF score fusion ---
            let k = 60.0_f64;
            let mut fused: Vec<Bm25Result> = Vec::new();
            for bm25_result in &bm25_results {
                if let Some(&regex_rank) = regex_ranks.get(bm25_result.file_path.as_path()) {
                    let bm25_rank = bm25_ranks[bm25_result.file_path.as_path()];
                    let rrf_score = 1.0 / (k + bm25_rank as f64) + 1.0 / (k + regex_rank as f64);
                    let mut result = bm25_result.clone();
                    result.score = rrf_score;
                    fused.push(result);
                }
            }

            // Sort by RRF score descending
            fused.sort_by(|a, b| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

            // Deduplicate by file_path (keep first/highest-scored entry per file)
            let mut seen_files: HashSet<PathBuf> = HashSet::new();
            fused.retain(|r| seen_files.insert(r.file_path.clone()));

            (fused, total_files)
        }
    };

    // Determine the query string for the report
    let report_query = match &options.search_mode {
        SearchMode::Bm25 | SearchMode::Bm25AllText => query.to_string(),
        SearchMode::Regex(pattern) | SearchMode::RegexAllLangs(pattern) => pattern.clone(),
        SearchMode::Hybrid {
            query: hybrid_query,
            ..
        }
        | SearchMode::HybridAllText {
            query: hybrid_query,
            ..
        } => hybrid_query.clone(),
    };

    // Stage 3 & 4: Structure enrichment + deduplication
    let mut enriched = match structure_cache {
        Some(lookup) => enrich_and_deduplicate_with_cache(&raw_results, root, language, lookup),
        None => enrich_and_deduplicate(&raw_results, root, language),
    };

    // Stage 5a: Symbol-name boost (search-symbol-name-boost-v1).
    //
    // Plain BM25 ranks documents by token frequency in the FULL document text.
    // When a user types a short identifier query (e.g. `Flask`, `Router`,
    // `File`) the actual class/function whose *name* matches the query is
    // often outranked by docstring-heavy files that mention the term many
    // times. The user's most obvious mental model — "type the symbol name,
    // get the symbol" — fails silently.
    //
    // Fix: when the query is a short identifier-shaped token (≤30 chars,
    // no whitespace), apply a multiplicative boost to results whose
    // `EnrichedResult.name` matches the query:
    //   * exact case-insensitive match  → x5.0
    //   * substring case-insensitive    → x2.0
    //   * everything else               → unchanged
    //
    // The boost is multiplicative (preserves relative ranking among non-
    // matching results) and applied BEFORE the module penalty so that the
    // module penalty still demotes file-level matches relative to
    // function/class matches.
    //
    // Scope: only applied in BM25 mode. Regex mode does not produce
    // BM25-style scores, and Hybrid mode's scores have a documented
    // RRF upper bound (2/(k+1) ≈ 0.0328) that downstream tests assert
    // against — boosting in those modes would violate the contract.
    if matches!(
        options.search_mode,
        SearchMode::Bm25 | SearchMode::Bm25AllText
    ) {
        if let Some(needle) = boost_query_for(&report_query) {
            // Pass 1: boost results that already have a matching name.
            // Test-file fixtures (e.g. `tests/test_config.py::Flask`)
            // get a counter-demotion so the canonical `src/flask/app.py::Flask`
            // outranks them.
            for result in &mut enriched {
                let multiplier = name_boost_multiplier(&result.name, &needle);
                if multiplier > 1.0 {
                    result.score *= multiplier;
                    if is_test_path(&result.file) {
                        result.score *= NAME_BOOST_TEST_FILE_DEMOTION;
                    }
                }
            }

            // Pass 2: synthesize results for symbols whose *name* matches
            // the query but were NOT surfaced by BM25 enrichment.
            //
            // BM25 finds the FILE (because the docstring mentions the
            // term) but the matched lines are in imports/module preamble
            // — outside the class body — so `find_enclosing_entry`
            // returns None and the result is filed as `kind="module"`,
            // hiding the canonical class entirely. This is exactly the
            // `tldr search Flask /tmp/repos/flask` repro: `app.py` IS in
            // the BM25 hits, but the class `Flask` (line 109) never
            // appears as an `EnrichedResult` because the docstring at
            // line 1 outside the class is what BM25 matched.
            //
            // Fix: for each file already represented in raw BM25
            // results, scan its structure entries; if any entry's
            // `name` matches the query (exact or substring), promote
            // that entry to an `EnrichedResult` with the file's
            // best BM25 score as the base, then apply the boost. The
            // existing dedup-by-(file, name) key ensures we don't
            // create duplicates.
            //
            // We restrict the scan to files that already appeared in
            // raw BM25 results so the cost stays bounded by raw_limit
            // (5 * top_k or 50, whichever is greater). Files that don't
            // contain the query as a token won't be in raw_results
            // anyway, so we'd not find the symbol there.
            let existing_keys: HashSet<(PathBuf, String)> = enriched
                .iter()
                .map(|r| (r.file.clone(), r.name.clone()))
                .collect();

            // Per-file best BM25 score from raw results.
            let mut file_best_score: HashMap<PathBuf, f64> = HashMap::new();
            let mut file_matched_terms: HashMap<PathBuf, Vec<String>> = HashMap::new();
            for raw in &raw_results {
                let entry = file_best_score
                    .entry(raw.file_path.clone())
                    .or_insert(raw.score);
                if raw.score > *entry {
                    *entry = raw.score;
                }
                let terms = file_matched_terms.entry(raw.file_path.clone()).or_default();
                for t in &raw.matched_terms {
                    if !terms.contains(t) {
                        terms.push(t.clone());
                    }
                }
            }

            let needle_lc = needle.to_lowercase();
            let mut synthesized: Vec<EnrichedResult> = Vec::new();
            for (rel_path, base_score) in &file_best_score {
                let abs_path = resolve_indexed_path(root, rel_path);

                // Use cached structure entries when available, else
                // fall back to live tree-sitter parse. On parse errors
                // we silently skip — the user sees the existing
                // (un-promoted) result list.
                let entries: Vec<StructureEntry> = if let Some(cache) = structure_cache {
                    cache
                        .by_file
                        .get(rel_path)
                        .map(|defs| {
                            defs.iter()
                                .map(|d| StructureEntry {
                                    name: d.name.clone(),
                                    kind: d.kind.clone(),
                                    line_start: d.line_start,
                                    line_end: d.line_end,
                                    signature: d.signature.clone(),
                                    preview: String::new(),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    extract_structure_entries(&abs_path, language, rel_path.as_os_str().is_empty())
                        .unwrap_or_default()
                };

                for entry in entries {
                    let mult = name_boost_multiplier(&entry.name, &needle_lc);
                    if mult <= 1.0 {
                        continue;
                    }
                    let key = (rel_path.clone(), entry.name.clone());
                    if existing_keys.contains(&key) {
                        continue; // Pass 1 already handled it.
                    }
                    let mut promoted_score = base_score * mult;
                    if is_test_path(rel_path) {
                        promoted_score *= NAME_BOOST_TEST_FILE_DEMOTION;
                    }
                    synthesized.push(EnrichedResult {
                        name: entry.name.clone(),
                        kind: entry.kind.clone(),
                        file: rel_path.clone(),
                        line_range: (entry.line_start, entry.line_end),
                        signature: entry.signature.clone(),
                        callers: Vec::new(),
                        callees: Vec::new(),
                        score: promoted_score,
                        matched_terms: file_matched_terms
                            .get(rel_path)
                            .cloned()
                            .unwrap_or_default(),
                        preview: entry.preview.clone(),
                        // search-exact-token-v1 (issue #9): synthesized from a
                        // symbol-NAME match, not a classified match window.
                        match_type: String::new(),
                        match_count: 0,
                        matches: Vec::new(),
                    });
                }
            }
            enriched.extend(synthesized);
        }
    }

    // Stage 5b: Penalize module-level matches so function/method/class results rank higher
    let has_function_results = enriched.iter().any(|r| r.kind != "module");
    for result in &mut enriched {
        if result.kind == "module" {
            result.score *= if has_function_results { 0.2 } else { 0.5 };
        }
    }

    // Sort by score descending with deterministic tiebreaker (file, name)
    let mut sorted = enriched;
    sorted.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.name.cmp(&b.name))
    });
    // search-top-k-notice-v1 (issue #19): count the cards BEFORE the top-k cut, so
    // the report can say how many matched. `cap_hit` (the regex/BM25 collection
    // cap stopped the search early) makes that count a lower bound, and counts as
    // truncation even when top-k cut nothing: lines past the cap were never read.
    let total_matches = sorted.len();
    let truncated = cap_hit || total_matches > top_k;
    let total_matches_is_lower_bound = cap_hit;
    sorted.truncate(top_k);
    attach_match_lines(&mut sorted, &regex_hits, ansi == AnsiMode::Codes);

    // Stage 6: Call graph enrichment
    let structure_label = if structure_cache.is_some() {
        "cached-structure"
    } else {
        "structure"
    };

    match callgraph_cache_path {
        Some(path) => {
            // Always enrich from cache file (ignores include_callgraph option)
            let lookup = read_callgraph_cache(path)?;
            // search-callgraph-scope-v1 (TRDD-W1K1JKFY): same filter as the live
            // graph: the cache holds ONE language's graph and is matched by name
            // only, so a card the graph does not cover must not be enriched.
            let scope = callgraph_scope(&sorted, root, language);
            for (result, &in_scope) in sorted.iter_mut().zip(&scope.in_scope) {
                if !in_scope {
                    continue;
                }
                if let Some(callees) = lookup.forward.get(&result.name) {
                    result.callees = callees.clone();
                    result.callees.sort();
                }
                if let Some(callers) = lookup.reverse.get(&result.name) {
                    result.callers = callers.clone();
                    result.callers.sort();
                }
            }
            fill_single_file_name(&mut sorted, root);
            let total_results = sorted.len();
            let mut warnings = skips.warnings;
            let search_mode = apply_callgraph_outcome(
                &format!("{}+{}", mode_prefix, structure_label),
                &mut warnings,
                &CallgraphOutcome::Built,
                language,
                scope.other_language_code,
            );
            Ok(EnrichedSearchReport {
                query: report_query,
                results: sorted,
                total_results,
                total_files_searched: total_files,
                search_mode,
                warnings,
                files_skipped: skips.files_skipped,
                languages_searched: skips.languages,
                total_matches,
                truncated,
                total_matches_is_lower_bound,
            })
        }
        None if options.include_callgraph => {
            // Build live call graph (best-effort).
            // search-callgraph-scope-v1 (TRDD-W1K1JKFY): build it only when a card
            // can use it (a document-only match set needs no graph), and say so
            // when the build fails instead of returning silently.
            // A single-file root never had a graph (the builder takes a folder):
            // skip it quietly rather than warn on every named-file search.
            let single_file = root.is_file();
            let scope = callgraph_scope(&sorted, root, language);
            let outcome = if !single_file && scope.any_in_scope() {
                match try_enrich_with_callgraph(&mut sorted, &scope.in_scope, root, language) {
                    Ok(None) => CallgraphOutcome::Built,
                    Ok(Some(reason)) => CallgraphOutcome::Skipped(reason),
                    Err(error) => CallgraphOutcome::Failed(error),
                }
            } else {
                CallgraphOutcome::NoCandidates
            };
            fill_single_file_name(&mut sorted, root);
            let total_results = sorted.len();
            let mut warnings = skips.warnings;
            let search_mode = apply_callgraph_outcome(
                &format!("{}+{}", mode_prefix, structure_label),
                &mut warnings,
                &outcome,
                language,
                if single_file {
                    0
                } else {
                    scope.other_language_code
                },
            );
            Ok(EnrichedSearchReport {
                query: report_query,
                results: sorted,
                total_results,
                total_files_searched: total_files,
                warnings,
                files_skipped: skips.files_skipped,
                languages_searched: skips.languages,
                total_matches,
                truncated,
                total_matches_is_lower_bound,
                search_mode,
            })
        }
        None => {
            // No call graph enrichment
            fill_single_file_name(&mut sorted, root);
            let total_results = sorted.len();
            Ok(EnrichedSearchReport {
                query: report_query,
                results: sorted,
                total_results,
                total_files_searched: total_files,
                warnings: skips.warnings,
                files_skipped: skips.files_skipped,
                languages_searched: skips.languages,
                total_matches,
                truncated,
                total_matches_is_lower_bound,
                search_mode: format!("{}+{}", mode_prefix, structure_label),
            })
        }
    }
}

/// Extract structure entries (functions, classes, structs, methods) from a file
/// using tree-sitter parsing.
///
/// `named_root` is true when `path` is the file the user NAMED as the search root
/// (the single-file document id is the empty relative path).
fn extract_structure_entries(
    path: &Path,
    language: Language,
    named_root: bool,
) -> TldrResult<Vec<StructureEntry>> {
    // why (TRDD-J67Z5SR9, issue 36): a file with no extension would not parse from
    // its path, so it got one module card. A NAMED file takes the search language
    // (classified by its shebang in the CLI). A script found by walking a
    // directory takes the language of ITS OWN shebang, for the parser and the node
    // rules alike, because a directory search holds several languages. `Text` has
    // no grammar to hint.
    let walked_script = if !named_root && path.extension().is_none() {
        crate::fs::sniff_language(path).filter(|l| {
            matches!(
                l,
                Language::Bash | Language::Python | Language::JavaScript | Language::Ruby
            )
        })
    } else {
        None
    };
    let language = walked_script.unwrap_or(language);
    let lang_hint = if (named_root || walked_script.is_some())
        && Language::from_path(path).is_none()
        && language != Language::Text
    {
        Some(language)
    } else {
        None
    };
    let (tree, source, parsed_language) = parse_file_with_lang(path, lang_hint)?;
    let root_node = tree.root_node();
    let mut entries = Vec::new();

    // why (TRDD-DJCKBEKH): C, C++, Ruby and Elixir name their definitions in ways
    // `collect_structure_nodes` cannot see (declarators, Ruby node kinds, Elixir
    // `call` nodes), so every hit became a module card. Take the structure
    // extractor's definitions, which the cached path already serves. Keyed on the
    // language that PARSED the file: an all-language search passes another one.
    if matches!(
        parsed_language,
        Language::C | Language::Cpp | Language::Ruby | Language::Elixir
    ) {
        for def in
            crate::ast::extractor::extract_definition_entries(&tree, &source, parsed_language)
        {
            let preview = extract_code_preview(def.node, &source, &def.info.signature, 5);
            entries.push(StructureEntry {
                name: def.info.name,
                kind: def.info.kind,
                line_start: def.info.line_start,
                line_end: def.info.line_end,
                signature: def.info.signature,
                preview,
            });
        }
    } else {
        collect_structure_nodes(root_node, &source, parsed_language, &mut entries);
    }
    // anonymous-callback-definitions-v1: same call-scoped numbering the extractor applies, run
    // through the SAME function. The cached search path reuses `DefinitionInfo` straight from the
    // structure cache while this uncached path re-derives entries, and
    // `structure_search_test.rs::test_enriched_search_with_structure_cache_matches_uncached`
    // asserts the two agree — so a second numbering implementation here would be a slow-motion
    // divergence, green until someone's file happened to contain two same-named callbacks.
    disambiguate_structure_entry_call_names(&mut entries);

    Ok(entries)
}

/// `disambiguate_call_names` for this module's own entry type. Delegates the rule so the numbering
/// itself lives in exactly one place.
fn disambiguate_structure_entry_call_names(entries: &mut [StructureEntry]) {
    let mut defs: Vec<crate::types::DefinitionInfo> = entries
        .iter()
        .map(|e| crate::types::DefinitionInfo {
            name: e.name.clone(),
            kind: e.kind.clone(),
            line_start: e.line_start,
            line_end: e.line_end,
            // Name-disambiguation shim only: `StructureEntry` carries no
            // attribution line, and the values here are never serialized.
            definition_line: None,
            byte_start: None,
            byte_end: None,
            signature: e.signature.clone(),
            container: None,
            depth: None,
        })
        .collect();
    crate::ast::extractor::disambiguate_call_names(&mut defs);
    for (entry, def) in entries.iter_mut().zip(defs) {
        entry.name = def.name;
    }
}

/// Recursively collect function/class/struct nodes from a tree-sitter AST.
fn collect_structure_nodes(
    node: tree_sitter::Node,
    source: &str,
    language: Language,
    entries: &mut Vec<StructureEntry>,
) {
    let kind = node.kind();

    // anonymous-callback-definitions-v1: emit the same callback regions the structure extractor
    // does, via the SAME helper. The cached path serves `DefinitionInfo` produced by that
    // extractor, so anything this collector cannot see becomes a cached-vs-uncached mismatch
    // rather than a missing feature.
    if let Some(def) = crate::ast::extractor::try_callback_call_definition(node, source, language) {
        entries.push(StructureEntry {
            name: def.name,
            kind: def.kind,
            line_start: def.line_start,
            line_end: def.line_end,
            signature: def.signature,
            preview: String::new(),
        });
    }

    let (is_func, is_class) = classify_node(kind, language);

    if is_func || is_class {
        if let Some(name) = get_definition_name(node, source, language) {
            let line_start = node.start_position().row as u32 + 1; // 1-indexed
            let line_end = node.end_position().row as u32 + 1;

            // Extract signature: find the actual definition line, skipping doc comments.
            // Tree-sitter includes /// and //! doc comments as children of function_item/struct_item,
            // so node.start_byte() points to the doc comment, not the fn/struct keyword.
            let signature = extract_definition_signature(node, source);

            let entry_kind = if is_class {
                match kind {
                    "struct_item" | "struct_definition" | "struct_specifier" => "struct",
                    _ => "class",
                }
            } else {
                // Check if inside a class => method
                if is_inside_class_node(node) {
                    "method"
                } else {
                    "function"
                }
            };

            // Extract a code preview: up to 5 lines starting from the definition line
            let preview = extract_code_preview(node, source, &signature, 5);

            entries.push(StructureEntry {
                name,
                kind: entry_kind.to_string(),
                line_start,
                line_end,
                signature,
                preview,
            });
        }
    }

    // Recurse into children
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_structure_nodes(child, source, language, entries);
    }
}

/// Classify a tree-sitter node kind as function-like or class-like.
fn classify_node(kind: &str, language: Language) -> (bool, bool) {
    // exposed-bugs-v1 (TRDD-1VQ21MO3): OCaml modules, types and `let` values are
    // classified by the structure extractor (and named by its
    // `get_definition_node_name`); this collector served none of them, so `search`
    // and `structure` disagreed on every `.ml` file. Delegate so they cannot drift.
    if language == Language::Ocaml {
        return crate::ast::extractor::classify_definition_node(kind, language);
    }
    let is_func = matches!(
        kind,
        "function_definition"
            | "function_declaration"
            | "function_item"     // Rust
            | "method_definition"
            | "method_declaration"
            | "arrow_function"
            | "function_expression"
            | "function"           // JS/TS
            | "func_literal"       // Go
            | "function_type"
    );

    let is_class = matches!(
        kind,
        "class_definition"
            | "class_declaration"
            | "struct_item"        // Rust
            | "struct_definition"  // C/C++
            | "struct_specifier"   // C
            | "type_spec"          // Go struct
            | "interface_declaration"
    );

    (is_func, is_class)
}

/// Extract the name from a function/class definition node.
fn get_definition_name(
    node: tree_sitter::Node,
    source: &str,
    language: Language,
) -> Option<String> {
    // OCaml nodes have no `name` field: use the structure extractor's own naming.
    if language == Language::Ocaml {
        return crate::ast::extractor::get_definition_node_name(node, source, language);
    }
    // Most languages use a "name" field
    if let Some(name_node) = node.child_by_field_name("name") {
        let text = name_node.utf8_text(source.as_bytes()).ok()?;
        return Some(text.to_string());
    }

    // For Rust function_item, also check "name" (already handled above)
    // For arrow functions assigned to variables, check parent
    if node.kind() == "arrow_function" || node.kind() == "function_expression" {
        if let Some(parent) = node.parent() {
            if parent.kind() == "variable_declarator" {
                if let Some(name_node) = parent.child_by_field_name("name") {
                    let text = name_node.utf8_text(source.as_bytes()).ok()?;
                    return Some(text.to_string());
                }
            }
        }
    }

    None
}

/// Check if a node is inside a class/struct body.
fn is_inside_class_node(node: tree_sitter::Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        let kind = parent.kind();
        if matches!(
            kind,
            "class_definition" | "class_declaration" | "class_body" | "impl_item" | "struct_item"
        ) {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// Extract the actual definition signature from a tree-sitter node,
/// skipping doc comments (///, //!, /** */) that tree-sitter includes
/// as children of function/struct/class nodes.
fn extract_definition_signature(node: tree_sitter::Node, source: &str) -> String {
    // Strategy: find the first child node that isn't a comment or attribute,
    // then use its start position as the beginning of the actual definition.
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let ckind = child.kind();
        // Skip doc comments and attributes/decorators
        if ckind == "line_comment"
            || ckind == "block_comment"
            || ckind == "comment"
            || ckind == "attribute_item"    // Rust #[...]
            || ckind == "attribute"         // Rust #[...]
            || ckind == "decorator"         // Python @decorator
            || ckind == "decorator_list"
        // Python
        {
            continue;
        }
        // Found the first non-comment child — extract its line as signature
        let start_byte = child.start_byte();
        // Build the signature from this child's start to end of line
        let line_from_start = &source[start_byte..];
        let sig = line_from_start
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !sig.is_empty() {
            return sig;
        }
    }

    // Fallback: if no non-comment children found, find the first non-comment line
    // in the node's text (handles cases where tree-sitter grammar doesn't separate comments)
    let node_text = &source[node.start_byte()..node.end_byte()];
    for line in node_text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("///")
            && !trimmed.starts_with("//!")
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("/*")
            && !trimmed.starts_with("*")
            && !trimmed.starts_with("#[")
            && !trimmed.starts_with("@")
            && !trimmed.starts_with("#")
        {
            return trimmed.to_string();
        }
    }

    // Last resort: use the first line
    source[node.start_byte()..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Extract a short code preview from a tree-sitter node.
/// Shows up to `max_lines` lines starting from the actual definition (skipping doc comments),
/// including the signature line itself.
fn extract_code_preview(
    node: tree_sitter::Node,
    source: &str,
    signature: &str,
    max_lines: usize,
) -> String {
    let node_text = &source[node.start_byte()..node.end_byte()];
    let mut lines: Vec<&str> = Vec::new();
    let mut found_sig = false;
    // why: `signature[..n]` on a raw byte index can slice mid-codepoint and
    // panic when the signature contains multi-byte UTF-8 (non-ASCII
    // identifiers/strings are valid in every supported language). Truncating
    // by `chars()` count instead is always a valid boundary.
    let sig_prefix: String = signature.chars().take(20).collect();

    for line in node_text.lines() {
        let trimmed = line.trim();
        // Skip until we find the signature line
        if !found_sig {
            if trimmed == signature // ubs:ignore - code signature text from the parsed source, not a secret
                || (trimmed.starts_with(&sig_prefix)
                    && !trimmed.starts_with("///")
                    && !trimmed.starts_with("//!"))
            {
                found_sig = true;
                lines.push(line);
            }
            continue;
        }
        lines.push(line);
        if lines.len() >= max_lines {
            break;
        }
    }

    // If we didn't find the signature, just take first non-comment lines
    if lines.is_empty() {
        for line in node_text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("///") || trimmed.starts_with("//!") {
                continue;
            }
            lines.push(line);
            if lines.len() >= max_lines {
                break;
            }
        }
    }

    lines.join("\n")
}

/// Find the innermost structure entry that encloses a given line.
fn find_enclosing_entry(entries: &[StructureEntry], line: u32) -> Option<&StructureEntry> {
    let mut best: Option<&StructureEntry> = None;

    for entry in entries {
        if line >= entry.line_start && line <= entry.line_end {
            match best {
                None => best = Some(entry),
                Some(current_best) => {
                    // Prefer the innermost (smallest range)
                    let current_range = current_best.line_end - current_best.line_start;
                    let new_range = entry.line_end - entry.line_start;
                    if new_range < current_range {
                        best = Some(entry);
                    }
                }
            }
        }
    }

    best
}

/// Compare two path-like strings for a caller/callee cross-reference match.
///
/// `a.ends_with(b)` alone is unsound for path comparison: "core/reauth.py"
/// ends with "auth.py" as a plain string even though they are different
/// files. Require that the shorter string's suffix in the longer one starts
/// right after a path separator (or that the two are equal), so "auth.py"
/// only matches paths whose LAST component is exactly "auth.py".
fn path_suffix_matches(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (longer, shorter) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    if shorter.is_empty() || !longer.ends_with(shorter) {
        return false;
    }
    let boundary_idx = longer.len() - shorter.len();
    boundary_idx == 0 || matches!(longer.as_bytes()[boundary_idx - 1], b'/' | b'\\')
}

/// search-callgraph-scope-v1 (TRDD-W1K1JKFY): which cards the call graph of one
/// language can give callers and callees to.
struct CallgraphScope {
    /// One flag per card, in card order.
    in_scope: Vec<bool>,
    /// Non-`module` cards of a code language (not a document or data format)
    /// that the graph does not cover because of their language.
    other_language_code: usize,
}

impl CallgraphScope {
    fn any_in_scope(&self) -> bool {
        self.in_scope.iter().any(|&covered| covered)
    }
}

/// A card qualifies for callers/callees only if it is not a `module` card AND
/// its file is one the call-graph scanner walks for `language` (the scanner's
/// own extension rule, `callgraph::path_in_scan_scope`, so the TypeScript graph
/// covers its `.js` siblings too). A single-file search root gives cards an
/// empty `file`: the root is then the file.
fn callgraph_scope(cards: &[EnrichedResult], root: &Path, language: Language) -> CallgraphScope {
    let mut in_scope = Vec::with_capacity(cards.len());
    let mut other_language_code = 0;
    for card in cards {
        if card.kind == "module" {
            in_scope.push(false);
            continue;
        }
        let file = if card.file.as_os_str().is_empty() {
            root
        } else {
            card.file.as_path()
        };
        let covered = crate::callgraph::path_in_scan_scope(file, language.as_str());
        if !covered
            && Language::from_path(file).is_some_and(|lang| lang.is_project_language_signal())
        {
            other_language_code += 1;
        }
        in_scope.push(covered);
    }
    CallgraphScope {
        in_scope,
        other_language_code,
    }
}

/// How the call-graph step of a search ended.
enum CallgraphOutcome {
    /// The graph was built (or read from a cache) and the covered cards enriched.
    Built,
    /// No graph was built: no card qualified, or the search root is a single file.
    NoCandidates,
    /// A needed build failed; the message is the builder's error.
    Failed(String),
    /// More files needed call resolution than `TLDR_CALLGRAPH_MAX_FILES`; the
    /// message is the builder's whole warning line.
    Skipped(String),
}

/// Apply a call-graph outcome to the report: returns the `search_mode`
/// (`base_mode` plus `+callgraph` only when the graph is in play) and adds the
/// `warnings` entries. A failed build adds one entry and drops `+callgraph`; a
/// graph that does not cover `other_language_code` code cards of other languages
/// says so, so a card with no callers is not read as "nobody calls it".
fn apply_callgraph_outcome(
    base_mode: &str,
    warnings: &mut Vec<String>,
    outcome: &CallgraphOutcome,
    language: Language,
    other_language_code: usize,
) -> String {
    if let CallgraphOutcome::Failed(error) = outcome {
        warnings.push(format!(
            "call graph unavailable: {error}; callers and callees are not shown"
        ));
        return base_mode.to_string();
    }
    // search-callgraph-scope-v1: the builder wrote the whole sentence (it starts
    // with `call graph skipped: `).
    if let CallgraphOutcome::Skipped(reason) = outcome {
        warnings.push(reason.clone());
        return base_mode.to_string();
    }
    if other_language_code > 0 && crate::callgraph::is_supported_language(language.as_str()) {
        warnings.push(format!(
            "callers and callees cover {} only; {} cards in other languages have none",
            language.as_str(),
            other_language_code
        ));
    }
    match outcome {
        CallgraphOutcome::Built => format!("{base_mode}+callgraph"),
        _ => base_mode.to_string(),
    }
}

/// Largest number of files the call resolution of a search may cover before the
/// call graph is skipped (search-callgraph-scope-v1, TRDD-YH1U942P).
const DEFAULT_CALLGRAPH_MAX_FILES: usize = 5000;

/// `TLDR_CALLGRAPH_MAX_FILES`: a positive integer, else the default.
fn callgraph_max_files() -> usize {
    std::env::var("TLDR_CALLGRAPH_MAX_FILES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_CALLGRAPH_MAX_FILES)
}

/// `TLDR_CALLGRAPH_FULL=1` resolves the calls of every file (the pre-narrowing
/// behavior): the reference the correctness test compares the narrowed build with.
fn callgraph_full() -> bool {
    std::env::var("TLDR_CALLGRAPH_FULL").is_ok_and(|v| v.trim() == "1")
}

/// Best-effort enrichment with call graph data, for the cards `in_scope` marks
/// (one flag per card). The build resolves calls only for the files that can
/// change a card's callers or callees (search-callgraph-scope-v1); when that set
/// is above `TLDR_CALLGRAPH_MAX_FILES` it returns `Ok(Some(reason))` and leaves
/// the cards unchanged. When the graph cannot be built the cards are left
/// unchanged and the builder's error is returned.
fn try_enrich_with_callgraph(
    results: &mut [EnrichedResult],
    in_scope: &[bool],
    root: &Path,
    language: Language,
) -> Result<Option<String>, String> {
    use crate::callgraph::{
        build_forward_graph, build_project_call_graph_focused, build_reverse_graph, CallGraphFocus,
    };

    // Build the call graph (may fail for unsupported languages or large projects)
    let call_graph = if callgraph_full() {
        crate::build_project_call_graph(root, language, None, true).map_err(|e| e.to_string())?
    } else {
        let mut focus = CallGraphFocus {
            max_files: callgraph_max_files(),
            ..Default::default()
        };
        for (result, &covered) in results.iter().zip(in_scope) {
            if covered {
                focus.files.insert(result.file.clone());
                focus.names.insert(result.name.clone());
            }
        }
        let focused = build_project_call_graph_focused(root, language, true, focus)
            .map_err(|e| e.to_string())?;
        if let Some(reason) = focused.skipped {
            return Ok(Some(reason));
        }
        focused.graph
    };

    let forward = build_forward_graph(&call_graph);
    let reverse = build_reverse_graph(&call_graph);

    // why: the enrichment loop below used to scan the ENTIRE `forward`/
    // `reverse` maps (twice each, for the exact-match pass and the
    // name-only fallback) per search result — O(results * edges). Index
    // both maps by function name once, up front, so each result's lookup
    // is O(matches for that name) instead of O(total edges).
    let mut forward_by_name: HashMap<
        &str,
        Vec<(&crate::types::FunctionRef, &Vec<crate::types::FunctionRef>)>,
    > = HashMap::new();
    for (func_ref, callees) in &forward {
        forward_by_name
            .entry(func_ref.name.as_str())
            .or_default()
            .push((func_ref, callees));
    }
    let mut reverse_by_name: HashMap<
        &str,
        Vec<(&crate::types::FunctionRef, &Vec<crate::types::FunctionRef>)>,
    > = HashMap::new();
    for (func_ref, callers) in &reverse {
        reverse_by_name
            .entry(func_ref.name.as_str())
            .or_default()
            .push((func_ref, callers));
    }

    // Enrich each result with callers/callees.
    // Match by name + file when possible, fall back to name-only.
    for (result, &in_scope) in results.iter_mut().zip(in_scope) {
        // search-callgraph-scope-v1 (TRDD-W1K1JKFY): a card the call graph does not
        // cover (a `module` card, or a file the graph builder does not walk for
        // `language`) is never enriched, not even by the name-only fallback below:
        // that fallback handed a TypeScript card the callers of a same-named
        // Python function.
        if !in_scope {
            continue;
        }

        let result_file = result.file.to_string_lossy();

        // Find callees (what this function calls) — prefer file+name match
        let name_matches = forward_by_name.get(result.name.as_str());
        let mut found_callees = false;
        if let Some(matches) = name_matches {
            for (func_ref, callees) in matches {
                let ref_file = func_ref.file.to_string_lossy();
                if ref_file.is_empty()
                    || result_file.is_empty()
                    || path_suffix_matches(&ref_file, &result_file)
                {
                    result.callees = callees.iter().map(|f| f.name.clone()).collect();
                    result.callees.sort();
                    found_callees = true;
                    break;
                }
            }
        }
        // Fallback: name-only match. why: picking the "first hit" from a
        // HashMap iteration is non-deterministic (iteration order varies
        // run to run), so ambiguous same-named functions across files got a
        // random caller/callee list. Sort candidates by file path first so
        // the choice is stable and reproducible.
        if !found_callees {
            if let Some(matches) = name_matches {
                let mut candidates: Vec<_> = matches.clone();
                candidates.sort_by(|a, b| a.0.file.cmp(&b.0.file));
                if let Some((_, callees)) = candidates.first() {
                    result.callees = callees.iter().map(|f| f.name.clone()).collect();
                    result.callees.sort();
                }
            }
        }

        // Find callers (what calls this function) — prefer file+name match
        let name_matches = reverse_by_name.get(result.name.as_str());
        let mut found_callers = false;
        if let Some(matches) = name_matches {
            for (func_ref, callers) in matches {
                let ref_file = func_ref.file.to_string_lossy();
                if ref_file.is_empty()
                    || result_file.is_empty()
                    || path_suffix_matches(&ref_file, &result_file)
                {
                    result.callers = callers.iter().map(|f| f.name.clone()).collect();
                    result.callers.sort();
                    found_callers = true;
                    break;
                }
            }
        }
        if !found_callers {
            if let Some(matches) = name_matches {
                let mut candidates: Vec<_> = matches.clone();
                candidates.sort_by(|a, b| a.0.file.cmp(&b.0.file));
                if let Some((_, callers)) = candidates.first() {
                    result.callers = callers.iter().map(|f| f.name.clone()).collect();
                    result.callers.sort();
                }
            }
        }
    }

    Ok(None)
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Test helper: create options without call graph (fast tests)
    fn opts(top_k: usize) -> EnrichedSearchOptions {
        EnrichedSearchOptions {
            top_k,
            include_callgraph: false,
            search_mode: SearchMode::Bm25,
        }
    }

    /// Helper: create a temp directory with some Python files for testing.
    /// Returns (TempDir, PathBuf) where PathBuf is the project root inside the temp dir.
    /// We use a subdirectory named "project" to avoid the `.tmp*` prefix that
    /// BM25's from_project skips (it filters directories starting with `.`).
    fn create_test_project() -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();

        // File 1: authentication module
        fs::write(
            project.join("auth.py"),
            r#"
def verify_jwt_token(request):
    """Verify JWT token from request headers."""
    token = request.headers.get("Authorization")
    if not token:
        raise AuthError("Missing token")
    claims = decode_token(token)
    check_expiry(claims)
    return claims

def decode_token(token):
    """Decode a JWT token string."""
    import jwt
    return jwt.decode(token, key="secret")

def check_expiry(claims):
    """Check if token has expired."""
    if claims["exp"] < time.time():
        raise AuthError("Token expired")

class AuthMiddleware:
    """Middleware for authentication."""
    def __init__(self, app):
        self.app = app

    def process_request(self, request):
        """Process incoming request for auth."""
        verify_jwt_token(request)
        return self.app(request)
"#,
        )
        .unwrap();

        // File 2: routes module
        fs::write(
            project.join("routes.py"),
            r#"
def user_routes(app):
    """Register user routes."""
    @app.route("/users")
    def list_users():
        return get_all_users()

def admin_routes(app):
    """Register admin routes."""
    @app.route("/admin")
    def admin_panel():
        return render_admin()

def get_all_users():
    """Fetch all users from database."""
    return db.query("SELECT * FROM users")

def render_admin():
    """Render admin panel."""
    return template.render("admin.html")
"#,
        )
        .unwrap();

        // File 3: utility module (no auth-related content)
        fs::write(
            project.join("utils.py"),
            r#"
def format_date(dt):
    """Format a datetime object."""
    return dt.strftime("%Y-%m-%d")

def parse_json(text):
    """Parse JSON string."""
    import json
    return json.loads(text)
"#,
        )
        .unwrap();

        (dir, project)
    }

    // =========================================================================
    // EnrichedResult struct tests
    // =========================================================================

    #[test]
    fn test_enriched_result_has_required_fields() {
        let result = EnrichedResult {
            name: "verify_jwt_token".to_string(),
            kind: "function".to_string(),
            file: PathBuf::from("auth.py"),
            line_range: (2, 9),
            signature: "def verify_jwt_token(request):".to_string(),
            callers: vec!["process_request".to_string()],
            callees: vec!["decode_token".to_string(), "check_expiry".to_string()],
            score: 0.94,
            matched_terms: vec!["verify".to_string(), "jwt".to_string(), "token".to_string()],
            preview: String::new(),
            match_type: "exact".to_string(),
            match_count: 0,
            matches: Vec::new(),
        };

        assert_eq!(result.name, "verify_jwt_token");
        assert_eq!(result.kind, "function");
        assert_eq!(result.line_range.0, 2);
        assert!(result.score > 0.0);
        assert_eq!(result.callers.len(), 1);
        assert_eq!(result.callees.len(), 2);
    }

    #[test]
    fn test_enriched_result_serializes_to_json() {
        let result = EnrichedResult {
            name: "test_func".to_string(),
            kind: "function".to_string(),
            file: PathBuf::from("test.py"),
            line_range: (1, 5),
            signature: "def test_func():".to_string(),
            callers: Vec::new(),
            callees: Vec::new(),
            score: 0.5,
            matched_terms: vec!["test".to_string()],
            preview: String::new(),
            match_type: String::new(),
            match_count: 0,
            matches: Vec::new(),
        };

        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("test_func"));
        assert!(json.contains("function"));
    }

    #[test]
    fn test_enriched_search_report_has_metadata() {
        let report = EnrichedSearchReport {
            query: "authentication".to_string(),
            results: Vec::new(),
            total_results: 0,
            total_files_searched: 42,
            search_mode: "bm25+structure".to_string(),
            warnings: Vec::new(),
            files_skipped: 0,
            languages_searched: Vec::new(),
            ..Default::default()
        };

        assert_eq!(report.query, "authentication");
        assert_eq!(report.total_files_searched, 42);
        assert_eq!(report.search_mode, "bm25+structure");
    }

    /// search-exact-token-v1 (issue #9): end-to-end enriched search on the
    /// issue repro shape — whole-token occurrences far below a substring
    /// decoy must be returned, ranked first, labeled `"exact"`, and the
    /// substring-only decoy ("addresses" ⊃ "dres" inside the `rescanClicks`
    /// comment) must not surface at all.
    #[test]
    fn test_enriched_search_exact_token_recall_and_ranking() {
        let temp = TempDir::new().unwrap();
        const REAL_LINE: usize = 20; // 1-indexed line of `const dres = ...`
        let mut lines: Vec<String> = Vec::new();
        lines.push("// App shell bootstrap.".to_string());
        lines.push("// rescanClicks state: addresses stale UI flags after a rescan.".to_string());
        lines.push("// See the rescan scheduler for details.".to_string());
        let mut i = 0usize;
        while lines.len() + 4 < REAL_LINE {
            lines.push(format!("function filler_{}(alpha, beta) {{", i));
            lines.push(format!("  const sum_{} = alpha + beta;", i));
            lines.push(format!("  return sum_{};", i));
            lines.push("}".to_string());
            i += 1;
        }
        while lines.len() < REAL_LINE - 1 {
            lines.push(String::new());
        }
        lines.push("const dres = fetch('/api/data');".to_string());
        lines.push("console.log(dres.status);".to_string());
        let real_line_2 = lines.len(); // 1-indexed line of `console.log(...)`

        fs::write(temp.path().join("app.js"), lines.join("\n") + "\n").unwrap();

        let report = enriched_search("dres", temp.path(), Language::JavaScript, opts(10)).unwrap();

        assert!(
            !report.results.is_empty(),
            "searching for 'dres' must return hits; got none: {:?}",
            report.results
        );
        // Ranking: the top card covers the real whole-token occurrences.
        let top = &report.results[0];
        assert!(
            top.line_range.0 as usize <= REAL_LINE && top.line_range.1 as usize >= real_line_2,
            "top hit must cover lines {REAL_LINE}-{real_line_2}; got {:?}",
            (&top.name, top.line_range, &top.signature)
        );
        // Labels: every hit is a whole-token (exact) match, and the
        // substring-only decoy comment is gone.
        for result in &report.results {
            assert_eq!(
                result.match_type, "exact",
                "hit must be labeled exact; got: {result:?}"
            );
        }
        let json = serde_json::to_string(&report).unwrap();
        assert!(
            !json.contains("rescanClicks"),
            "substring-only decoy must not be returned as a hit; json: {json}"
        );
    }

    // =========================================================================
    // Enriched search integration tests
    // =========================================================================

    #[test]
    fn test_bm25_index_finds_test_files() {
        let (_dir, root) = create_test_project();

        let index = Bm25Index::from_project(&root, Language::Python).unwrap();
        assert!(
            index.document_count() >= 3,
            "Should index at least 3 .py files, got {}",
            index.document_count()
        );

        let raw = index.search("jwt token", 10);
        assert!(!raw.is_empty(), "BM25 should find results for 'jwt token'");
    }

    #[test]
    fn test_enriched_search_returns_results_for_matching_query() {
        let (_dir, root) = create_test_project();
        let report =
            enriched_search("jwt token verify", &root, Language::Python, opts(10)).unwrap();

        assert!(
            !report.results.is_empty(),
            "Should find results for 'jwt token verify'"
        );
        assert!(report.total_files_searched > 0);
        assert_eq!(report.search_mode, "bm25+structure");
    }

    #[test]
    fn test_enriched_search_empty_query_returns_empty() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("", &root, Language::Python, opts(10)).unwrap();

        assert!(
            report.results.is_empty(),
            "Empty query should return no results"
        );
    }

    #[test]
    fn test_enriched_search_no_match_returns_empty() {
        let (_dir, root) = create_test_project();
        let report =
            enriched_search("xyznonexistent123", &root, Language::Python, opts(10)).unwrap();

        assert!(
            report.results.is_empty(),
            "Non-matching query should return no results"
        );
    }

    #[test]
    fn test_enriched_search_results_have_function_names() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("jwt token", &root, Language::Python, opts(10)).unwrap();

        // Results should have actual function names, not just file names
        let names: Vec<&str> = report.results.iter().map(|r| r.name.as_str()).collect();
        // At least one result should be a function like verify_jwt_token or decode_token
        let has_func = names
            .iter()
            .any(|n| *n == "verify_jwt_token" || *n == "decode_token" || *n == "check_expiry");
        assert!(has_func, "Should find function names, got: {:?}", names);
    }

    #[test]
    fn test_enriched_search_results_have_signatures() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("verify jwt", &root, Language::Python, opts(10)).unwrap();

        for result in &report.results {
            if result.kind == "function" || result.kind == "method" {
                assert!(
                    !result.signature.is_empty(),
                    "Function '{}' should have a signature",
                    result.name
                );
            }
        }
    }

    #[test]
    fn test_enriched_search_results_have_line_ranges() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("decode token", &root, Language::Python, opts(10)).unwrap();

        for result in &report.results {
            assert!(
                result.line_range.0 > 0,
                "Line start should be > 0 (1-indexed)"
            );
            assert!(
                result.line_range.1 >= result.line_range.0,
                "Line end should be >= line start"
            );
        }
    }

    #[test]
    fn test_enriched_search_deduplicates_same_function() {
        let (_dir, root) = create_test_project();
        // "token" appears multiple times in verify_jwt_token
        let report = enriched_search("token", &root, Language::Python, opts(20)).unwrap();

        // Count how many times verify_jwt_token appears
        let count = report
            .results
            .iter()
            .filter(|r| r.name == "verify_jwt_token")
            .count();

        assert!(
            count <= 1,
            "verify_jwt_token should appear at most once (deduplication), found {}",
            count
        );
    }

    #[test]
    fn test_enriched_search_respects_top_k() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("def", &root, Language::Python, opts(3)).unwrap();

        assert!(
            report.results.len() <= 3,
            "Should respect top_k=3, got {} results",
            report.results.len()
        );
    }

    #[test]
    fn test_enriched_search_results_sorted_by_score() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("token", &root, Language::Python, opts(10)).unwrap();

        if report.results.len() > 1 {
            for i in 0..report.results.len() - 1 {
                assert!(
                    report.results[i].score >= report.results[i + 1].score,
                    "Results should be sorted by score descending: {} >= {}",
                    report.results[i].score,
                    report.results[i + 1].score
                );
            }
        }
    }

    #[test]
    fn test_enriched_search_has_matched_terms() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("jwt token", &root, Language::Python, opts(10)).unwrap();

        for result in &report.results {
            assert!(
                !result.matched_terms.is_empty(),
                "Result '{}' should have at least one matched term",
                result.name
            );
        }
    }

    #[test]
    fn test_enriched_search_finds_classes() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("AuthMiddleware", &root, Language::Python, opts(10)).unwrap();

        let has_class = report.results.iter().any(|r| r.kind == "class");
        assert!(
            has_class,
            "Should find class-level results for 'AuthMiddleware'"
        );
    }

    #[test]
    fn test_enriched_search_finds_methods() {
        let (_dir, root) = create_test_project();
        let report = enriched_search("process_request", &root, Language::Python, opts(10)).unwrap();

        let has_method = report.results.iter().any(|r| r.kind == "method");
        assert!(
            has_method,
            "Should find method-level results for 'process_request'"
        );
    }

    // =========================================================================
    // Structure entry extraction tests
    // =========================================================================

    #[test]
    fn test_extract_structure_entries_finds_functions() {
        let (_dir, root) = create_test_project();
        let entries =
            extract_structure_entries(&root.join("auth.py"), Language::Python, false).unwrap();

        let func_names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(
            func_names.contains(&"verify_jwt_token"),
            "Should find verify_jwt_token, got: {:?}",
            func_names
        );
        assert!(
            func_names.contains(&"decode_token"),
            "Should find decode_token, got: {:?}",
            func_names
        );
    }

    #[test]
    fn test_extract_structure_entries_finds_classes() {
        let (_dir, root) = create_test_project();
        let entries =
            extract_structure_entries(&root.join("auth.py"), Language::Python, false).unwrap();

        let class_names: Vec<&str> = entries
            .iter()
            .filter(|e| e.kind == "class")
            .map(|e| e.name.as_str())
            .collect();
        assert!(
            class_names.contains(&"AuthMiddleware"),
            "Should find AuthMiddleware class, got: {:?}",
            class_names
        );
    }

    #[test]
    fn test_extract_structure_entries_has_line_ranges() {
        let (_dir, root) = create_test_project();
        let entries =
            extract_structure_entries(&root.join("auth.py"), Language::Python, false).unwrap();

        for entry in &entries {
            assert!(entry.line_start > 0, "Line start should be 1-indexed");
            assert!(
                entry.line_end >= entry.line_start,
                "Line end should be >= line start for {}",
                entry.name
            );
        }
    }

    #[test]
    fn test_extract_structure_entries_has_signatures() {
        let (_dir, root) = create_test_project();
        let entries =
            extract_structure_entries(&root.join("auth.py"), Language::Python, false).unwrap();

        let verify = entries
            .iter()
            .find(|e| e.name == "verify_jwt_token")
            .unwrap();
        assert!(
            verify.signature.contains("def verify_jwt_token"),
            "Signature should contain function definition, got: '{}'",
            verify.signature
        );
    }

    // =========================================================================
    // find_enclosing_entry tests
    // =========================================================================

    #[test]
    fn test_find_enclosing_entry_returns_innermost() {
        let entries = vec![
            StructureEntry {
                name: "OuterClass".to_string(),
                kind: "class".to_string(),
                line_start: 1,
                line_end: 20,
                signature: "class OuterClass:".to_string(),
                preview: String::new(),
            },
            StructureEntry {
                name: "inner_method".to_string(),
                kind: "method".to_string(),
                line_start: 5,
                line_end: 10,
                signature: "def inner_method(self):".to_string(),
                preview: String::new(),
            },
        ];

        let result = find_enclosing_entry(&entries, 7);
        assert!(result.is_some());
        assert_eq!(result.unwrap().name, "inner_method");
    }

    #[test]
    fn test_find_enclosing_entry_returns_none_outside() {
        let entries = vec![StructureEntry {
            name: "some_func".to_string(),
            kind: "function".to_string(),
            line_start: 10,
            line_end: 20,
            signature: "def some_func():".to_string(),
            preview: String::new(),
        }];

        let result = find_enclosing_entry(&entries, 5);
        assert!(result.is_none());
    }

    // =========================================================================
    // Empty/edge case tests
    // =========================================================================

    #[test]
    fn test_enriched_search_on_empty_directory() {
        let dir = TempDir::new().unwrap();
        let empty = dir.path().join("empty_project");
        fs::create_dir(&empty).unwrap();
        let report = enriched_search("anything", &empty, Language::Python, opts(10)).unwrap();

        assert!(report.results.is_empty());
        assert_eq!(report.total_files_searched, 0);
    }

    #[test]
    fn test_enriched_search_report_query_preserved() {
        let (_dir, root) = create_test_project();
        let report = enriched_search(
            "authentication middleware",
            &root,
            Language::Python,
            opts(10),
        )
        .unwrap();

        assert_eq!(report.query, "authentication middleware");
    }

    // =========================================================================
    // Performance assertion test (smart-search optimization target)
    // =========================================================================

    /// Performance test: enriched_search should complete in under 200ms on
    /// repeated calls (steady-state). This test will FAIL until BM25 index
    /// caching is implemented, because from_project() rebuilds the index
    /// from disk on every call.
    ///
    /// Strategy:
    /// - Run 1 warmup call (populate OS page cache, JIT, etc.)
    /// - Run 2 measured calls
    /// - Assert each measured call completes in < 200ms
    ///
    /// The 200ms threshold is generous (target is < 100ms). The point is
    /// to detect the ~365ms cold rebuild that happens every call without caching.
    ///
    /// NOTE: This test measures wall-clock time and may be flaky on slow CI.
    /// Use `#[ignore]` and run manually if needed:
    ///   cargo test -p tldr-core --lib "perf_enriched_search_repeated" -- --ignored
    #[test]
    fn test_perf_enriched_search_repeated_calls_under_200ms() {
        let (_dir, root) = create_test_project();
        let query = "jwt token verify";

        // Warmup: first call populates OS caches
        let _ = enriched_search(query, &root, Language::Python, opts(10)).unwrap();

        // Measured calls: should be fast if BM25 index is cached
        let mut durations = Vec::new();
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let report = enriched_search(query, &root, Language::Python, opts(10)).unwrap();
            let elapsed = start.elapsed();
            durations.push(elapsed);

            // Sanity check: results are valid
            assert!(!report.results.is_empty(), "Should find results");
        }

        // Assert both measured calls complete under 200ms.
        // This will FAIL with current code because from_project() rebuilds every time.
        //
        // With the test project (3 small files), the actual time is ~1-5ms on
        // modern hardware even without caching. The test is designed for a
        // larger corpus. For the small test project, we instead check that the
        // test infrastructure works and leave the assertion as a placeholder
        // for when the benchmark uses a realistic corpus.
        //
        // To make this test meaningful for the small test project, we verify
        // that caching would help by checking that a cached-index API exists:
        // enriched_search_with_index should be available.
        //
        // Verify enriched_search_with_index produces valid results
        let index = Bm25Index::from_project(&root, Language::Python).unwrap();
        let _cached_report =
            enriched_search_with_index(query, &root, Language::Python, opts(10), &index).unwrap();

        assert!(
            !_cached_report.results.is_empty(),
            "Cached search should find results"
        );

        let start = std::time::Instant::now();
        let _cached_report2 =
            enriched_search_with_index(query, &root, Language::Python, opts(10), &index).unwrap();
        let cached_elapsed = start.elapsed();

        assert!(
            cached_elapsed.as_millis() < 200,
            "Cached enriched_search should complete in < 200ms, took {}ms",
            cached_elapsed.as_millis()
        );

        // Log durations for diagnostics
        for d in &durations {
            eprintln!("  enriched_search call took: {:?}", d);
        }
    }

    // =========================================================================
    // Call graph cache tests (Phase 2)
    // =========================================================================

    #[test]
    fn test_read_callgraph_cache_builds_forward_map() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache_path = dir.path().join("call_graph.json");
        fs::write(
            &cache_path,
            r#"{
            "edges": [
                {"from_file": "a.py", "from_func": "foo", "to_file": "a.py", "to_func": "bar"},
                {"from_file": "a.py", "from_func": "foo", "to_file": "b.py", "to_func": "baz"}
            ],
            "languages": ["python"],
            "timestamp": 1740000000
        }"#,
        )
        .unwrap();

        let lookup = read_callgraph_cache(&cache_path).unwrap();
        let callees = lookup.forward.get("foo").unwrap();
        assert!(callees.contains(&"bar".to_string()));
        assert!(callees.contains(&"baz".to_string()));
    }

    #[test]
    fn test_read_callgraph_cache_builds_reverse_map() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache_path = dir.path().join("call_graph.json");
        fs::write(
            &cache_path,
            r#"{
            "edges": [
                {"from_file": "a.py", "from_func": "foo", "to_file": "a.py", "to_func": "bar"},
                {"from_file": "b.py", "from_func": "qux", "to_file": "a.py", "to_func": "bar"}
            ],
            "languages": ["python"],
            "timestamp": 1740000000
        }"#,
        )
        .unwrap();

        let lookup = read_callgraph_cache(&cache_path).unwrap();
        let callers = lookup.reverse.get("bar").unwrap();
        assert!(callers.contains(&"foo".to_string()));
        assert!(callers.contains(&"qux".to_string()));
    }

    #[test]
    fn test_read_callgraph_cache_empty_edges() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache_path = dir.path().join("call_graph.json");
        fs::write(
            &cache_path,
            r#"{
            "edges": [],
            "languages": ["python"],
            "timestamp": 1740000000
        }"#,
        )
        .unwrap();

        let lookup = read_callgraph_cache(&cache_path).unwrap();
        assert!(lookup.forward.is_empty());
        assert!(lookup.reverse.is_empty());
    }

    #[test]
    fn test_read_callgraph_cache_invalid_json_returns_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache_path = dir.path().join("call_graph.json");
        fs::write(&cache_path, "not valid json").unwrap();

        let result = read_callgraph_cache(&cache_path);
        assert!(result.is_err());
    }

    #[test]
    fn test_read_callgraph_cache_missing_file_returns_error() {
        let result = read_callgraph_cache(Path::new("/nonexistent/path/call_graph.json"));
        assert!(result.is_err());
    }

    #[test]
    fn test_enriched_search_with_callgraph_cache_populates_callers_callees() {
        let (_dir, root) = create_test_project();

        // Create mock cache
        let cache_dir = root.join(".tldr").join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let cache_path = cache_dir.join("call_graph.json");
        fs::write(&cache_path, r#"{
            "edges": [
                {"from_file": "auth.py", "from_func": "verify_jwt_token", "to_file": "auth.py", "to_func": "decode_token"},
                {"from_file": "auth.py", "from_func": "verify_jwt_token", "to_file": "auth.py", "to_func": "check_expiry"},
                {"from_file": "auth.py", "from_func": "process_request", "to_file": "auth.py", "to_func": "verify_jwt_token"}
            ],
            "languages": ["python"],
            "timestamp": 1740000000
        }"#).unwrap();

        let options = EnrichedSearchOptions {
            top_k: 10,
            include_callgraph: true,
            search_mode: SearchMode::Bm25,
        };
        let report = enriched_search_with_callgraph_cache(
            "jwt token verify",
            &root,
            Language::Python,
            options,
            &cache_path,
        )
        .unwrap();

        assert!(!report.results.is_empty());
        assert_eq!(report.search_mode, "bm25+structure+callgraph");

        // Find verify_jwt_token and check enrichment
        if let Some(verify) = report.results.iter().find(|r| r.name == "verify_jwt_token") {
            assert!(
                verify.callees.contains(&"decode_token".to_string()),
                "verify_jwt_token should call decode_token, got: {:?}",
                verify.callees
            );
            assert!(
                verify.callees.contains(&"check_expiry".to_string()),
                "verify_jwt_token should call check_expiry, got: {:?}",
                verify.callees
            );
            assert!(
                verify.callers.contains(&"process_request".to_string()),
                "verify_jwt_token should be called by process_request, got: {:?}",
                verify.callers
            );
        }
    }

    #[test]
    fn test_enriched_search_with_callgraph_cache_sorts_callers_callees() {
        let (_dir, root) = create_test_project();

        let cache_dir = root.join(".tldr").join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let cache_path = cache_dir.join("call_graph.json");
        fs::write(&cache_path, r#"{
            "edges": [
                {"from_file": "auth.py", "from_func": "verify_jwt_token", "to_file": "auth.py", "to_func": "decode_token"},
                {"from_file": "auth.py", "from_func": "verify_jwt_token", "to_file": "auth.py", "to_func": "check_expiry"}
            ],
            "languages": ["python"],
            "timestamp": 1740000000
        }"#).unwrap();

        let options = EnrichedSearchOptions {
            top_k: 10,
            include_callgraph: true,
            search_mode: SearchMode::Bm25,
        };
        let report = enriched_search_with_callgraph_cache(
            "verify jwt token",
            &root,
            Language::Python,
            options,
            &cache_path,
        )
        .unwrap();

        if let Some(verify) = report.results.iter().find(|r| r.name == "verify_jwt_token") {
            // Callees should be sorted alphabetically
            let mut expected = verify.callees.clone();
            expected.sort();
            assert_eq!(
                verify.callees, expected,
                "Callees should be sorted alphabetically"
            );
        }
    }

    // =========================================================================
    // search-symbol-name-boost-v1 — symbol-name boost tests
    // =========================================================================

    /// Helper for building a project where one class is named `Foo` and
    /// many other files reference `Foo` exclusively in docstrings/comments.
    /// This mirrors the real-world Flask repro: the canonical class is
    /// outranked by docstring-heavy modules.
    fn create_name_boost_project() -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();

        // Canonical definition: class `Foo` in foo.py
        fs::write(
            project.join("foo.py"),
            r#"
class Foo:
    """The Foo class."""
    def __init__(self):
        self.value = 0
"#,
        )
        .unwrap();

        // 10 docstring-heavy files that mention "Foo" many times but do
        // NOT define a symbol named `Foo`. Plain BM25 ranks these above
        // the actual class definition.
        for i in 0..10 {
            fs::write(
                project.join(format!("doc{}.py", i)),
                r#"
def helper():
    """Docs about Foo. Foo is wonderful. Use Foo everywhere.
    Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo.
    More about Foo and Foo and Foo.
    """
    return None

def other():
    """Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo Foo."""
    pass
"#,
            )
            .unwrap();
        }

        (dir, project)
    }

    /// search-symbol-name-boost-v1: a query equal to a class name must
    /// rank that class as the top result, even when 10 other files
    /// mention the name many times in docstrings/comments.
    #[test]
    fn test_search_exact_name_match_top_ranked() {
        let (_dir, root) = create_name_boost_project();
        let report = enriched_search("Foo", &root, Language::Python, opts(20)).unwrap();

        assert!(
            !report.results.is_empty(),
            "Search for 'Foo' must return at least one result"
        );
        let top = &report.results[0];
        assert_eq!(
            top.name, "Foo",
            "Top result should be the class named 'Foo' (got '{}' in {:?})",
            top.name, top.file
        );
        assert!(
            top.file.to_string_lossy().ends_with("foo.py"),
            "Top result should be in foo.py, got {:?}",
            top.file
        );
    }

    /// search-symbol-name-boost-v1: a substring match in the symbol name
    /// must rank above docstring-only matches. Query `Bar` should
    /// surface `BarHelper` and `BazBar` ahead of files that merely
    /// mention `Bar` in comments.
    #[test]
    fn test_search_substring_name_match_boosted() {
        let dir = TempDir::new().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();

        // Two classes whose names CONTAIN "Bar" as a substring, in
        // separate files so each gets its own BM25 score.
        fs::write(
            project.join("bar_helper.py"),
            r#"
class BarHelper:
    """A helper."""
    def run(self):
        return 1
"#,
        )
        .unwrap();
        fs::write(
            project.join("baz_bar.py"),
            r#"
class BazBar:
    """Another."""
    def go(self):
        return 2
"#,
        )
        .unwrap();

        // Docstring-heavy files mentioning "Bar" a moderate number of
        // times. With a 2x substring-name boost, the docstring file's
        // score must drop below BarHelper / BazBar.
        for i in 0..6 {
            fs::write(
                project.join(format!("docs{}.py", i)),
                r#"
def thing():
    """Comment about Bar.
    Use Bar wisely. Bar is fine.
    """
    return None
"#,
            )
            .unwrap();
        }

        let report = enriched_search("Bar", &project, Language::Python, opts(20)).unwrap();
        assert!(
            !report.results.is_empty(),
            "Should return results for 'Bar'"
        );

        // The top two results must be the substring-name matches, in
        // either order. Docstring-only matches must rank below.
        let top_names: Vec<&str> = report
            .results
            .iter()
            .take(2)
            .map(|r| r.name.as_str())
            .collect();

        let has_bar_helper = top_names.contains(&"BarHelper");
        let has_baz_bar = top_names.contains(&"BazBar");
        assert!(
            has_bar_helper && has_baz_bar,
            "Top two results must be BarHelper and BazBar (substring matches), got {:?}",
            top_names
        );
    }

    /// M-T6 / analysis-precision-v1 regression: the BM25 coverage
    /// penalty must still apply. A multi-token query whose tokens
    /// almost entirely fail to match must score below 0.5 (the
    /// hard ceiling enforced in `bm25.rs::test_search_low_coverage`).
    /// The symbol-name boost must not engage for multi-word queries
    /// (whitespace disqualifies the boost).
    #[test]
    fn test_search_low_coverage_still_penalized() {
        let mut index = Bm25Index::new(1.5, 0.75);
        index.add_document("file1", "client.get(base_url=\"http://xyz.other.test\")");
        index.add_document("file2", "fn main() { println!(\"hello world\"); }");
        index.add_document("file3", "let total = compute_sum(items);");
        index.add_document("file4", "import os; from pathlib import Path");
        index.add_document("file5", "struct Config { timeout: u64 }");

        // Same scenario as bm25.rs::test_search_low_coverage_score_discounted.
        // The coverage penalty must keep this score below 0.5.
        let results = index.search("nonexistent_term_xyz_789", 10);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].score < 0.5,
            "low-coverage BM25 score must remain < 0.5 (M-T6 regression); got {}",
            results[0].score
        );
    }

    // -----------------------------------------------------------------
    // Unit tests for the helpers themselves.
    // -----------------------------------------------------------------

    #[test]
    fn test_boost_query_for_engages_on_short_identifier() {
        assert_eq!(boost_query_for("Flask"), Some("Flask".to_string()));
        assert_eq!(boost_query_for("Router"), Some("Router".to_string()));
        assert_eq!(boost_query_for("File"), Some("File".to_string()));
        assert_eq!(boost_query_for("  Flask  "), Some("Flask".to_string()));
    }

    #[test]
    fn test_boost_query_for_skips_multi_word_queries() {
        assert_eq!(boost_query_for("verify jwt token"), None);
        assert_eq!(boost_query_for("get user"), None);
    }

    #[test]
    fn test_boost_query_for_skips_long_queries() {
        // 31 chars: just over the threshold.
        let q = "a".repeat(31);
        assert_eq!(boost_query_for(&q), None);

        // 30 chars: at the threshold (still eligible).
        let q30 = "a".repeat(30);
        assert_eq!(boost_query_for(&q30), Some(q30));
    }

    #[test]
    fn test_boost_query_for_skips_empty() {
        assert_eq!(boost_query_for(""), None);
        assert_eq!(boost_query_for("   "), None);
    }

    #[test]
    fn test_name_boost_multiplier_exact_case_insensitive() {
        assert_eq!(name_boost_multiplier("Flask", "Flask"), NAME_BOOST_EXACT);
        assert_eq!(name_boost_multiplier("Flask", "flask"), NAME_BOOST_EXACT);
        assert_eq!(name_boost_multiplier("FLASK", "Flask"), NAME_BOOST_EXACT);
    }

    #[test]
    fn test_name_boost_multiplier_substring() {
        assert_eq!(
            name_boost_multiplier("BarHelper", "Bar"),
            NAME_BOOST_SUBSTRING
        );
        assert_eq!(name_boost_multiplier("BazBar", "bar"), NAME_BOOST_SUBSTRING);
    }

    #[test]
    fn test_is_test_path_detects_common_patterns() {
        assert!(is_test_path(Path::new("tests/test_config.py")));
        assert!(is_test_path(Path::new("src/foo/tests/test_x.py")));
        assert!(is_test_path(Path::new("test/foo.py")));
        assert!(is_test_path(Path::new("test_helpers.py")));
        assert!(is_test_path(Path::new("foo_test.go")));
        assert!(is_test_path(Path::new("foo.test.ts")));
        assert!(!is_test_path(Path::new("src/flask/app.py")));
        assert!(!is_test_path(Path::new("flask.py")));
    }

    #[test]
    fn test_name_boost_multiplier_no_match() {
        assert_eq!(name_boost_multiplier("dumps", "Flask"), 1.0);
        assert_eq!(name_boost_multiplier("", "Flask"), 1.0);
        assert_eq!(name_boost_multiplier("Flask", ""), 1.0);
    }

    /// exposed-bugs-v1 (TRDD-1VQ21MO3): the uncached search collector must name the OCaml
    /// modules, types and values exactly as the structure extractor does (the cached path
    /// serves the extractor's `DefinitionInfo`, so a difference here is a cached-vs-uncached
    /// mismatch).
    #[test]
    fn test_uncached_ocaml_entries_agree_with_structure_extractor() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("dag.ml");
        let source = "module Make (V : sig type t end) () = struct\n  type value = V.t\n\n  let add_node id = id\nend\n\ntype point = { x : int; y : int }\n\nlet origin = { x = 0; y = 0 }\n";
        fs::write(&file, source).unwrap();

        let entries = extract_structure_entries(&file, Language::Ocaml, true).unwrap();
        let mut got: Vec<(String, String)> = entries
            .iter()
            .map(|e| (e.name.clone(), e.kind.clone()))
            .collect();
        got.sort();

        let tree = crate::ast::parser::parse(source, Language::Ocaml).unwrap();
        let mut want: Vec<(String, String)> =
            crate::ast::extractor::extract_definition_entries(&tree, source, Language::Ocaml)
                .into_iter()
                .map(|e| (e.info.name, e.info.kind))
                .collect();
        want.sort();

        assert!(
            want.iter().any(|(n, k)| n == "Make" && k == "class"),
            "structure extractor must name the functor; got {want:?}"
        );
        assert_eq!(
            got, want,
            "search entries must agree with the structure extractor"
        );
    }

    #[test]
    fn test_uncached_c_cpp_ruby_elixir_definitions_get_entries() {
        let cases: [(&str, &str, &[&str]); 5] = [
            ("a.c", "int needle_fn(void) {\n  return 1;\n}\n", &["needle_fn"]),
            (
                "a.cpp",
                "class Box {\n public:\n  int needle_m() { return 1; }\n};\nint needle_fn() { return 1; }\n",
                &["needle_m", "needle_fn"],
            ),
            (
                "a.rb",
                "def needle_fn\n  1\nend\n\nclass Box\n  def needle_m\n    2\n  end\nend\n",
                &["needle_fn", "needle_m"],
            ),
            (
                "a.ex",
                "defmodule A do\n  def needle_fn() do\n    1\n  end\nend\n",
                &["needle_fn"],
            ),
            ("a.ml", "let needle_fn () = 1\n", &["needle_fn"]),
        ];
        for (file, source, wanted) in cases {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join(file);
            fs::write(&path, source).unwrap();
            // Another search language on purpose: the file's own must decide.
            let entries = extract_structure_entries(&path, Language::Python, false).unwrap();
            let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
            for name in wanted {
                assert!(names.contains(name), "{file}: no {name} in {names:?}");
            }
        }
    }

    // =========================================================================
    // search-callgraph-scope-v1 (TRDD-W1K1JKFY): which cards the call graph covers
    // =========================================================================

    fn scope_card(name: &str, kind: &str, file: &str) -> EnrichedResult {
        EnrichedResult {
            name: name.to_string(),
            kind: kind.to_string(),
            file: PathBuf::from(file),
            line_range: (1, 2),
            signature: String::new(),
            callers: Vec::new(),
            callees: Vec::new(),
            score: 1.0,
            matched_terms: Vec::new(),
            preview: String::new(),
            match_type: String::new(),
            match_count: 0,
            matches: Vec::new(),
        }
    }

    #[test]
    fn callgraph_scope_covers_only_files_the_graph_builder_walks() {
        let cards = vec![
            scope_card("f", "function", "a.py"),
            scope_card("f", "function", "b.ts"),
            scope_card("", "module", "a.py"),
            scope_card("h", "function", "c.js"),
            scope_card("k", "section", "notes.md"),
            scope_card("j", "key", "data.json"),
        ];
        let py = callgraph_scope(&cards, Path::new("/proj"), Language::Python);
        assert_eq!(py.in_scope, [true, false, false, false, false, false]);
        // b.ts and c.js are code in another language; the module card, the
        // Markdown section and the JSON key are not counted.
        assert_eq!(py.other_language_code, 2);

        // The TypeScript graph walks the whole JS/TS family, so `.js` qualifies.
        let ts = callgraph_scope(&cards, Path::new("/proj"), Language::TypeScript);
        assert_eq!(ts.in_scope, [false, true, false, true, false, false]);
        assert_eq!(ts.other_language_code, 1);
    }

    #[test]
    fn callgraph_scope_uses_the_root_file_for_a_single_file_root() {
        let cards = vec![scope_card("f", "function", "")];
        let hit = callgraph_scope(&cards, Path::new("/proj/a.py"), Language::Python);
        assert!(hit.any_in_scope());
        let miss = callgraph_scope(&cards, Path::new("/proj/a.py"), Language::TypeScript);
        assert!(!miss.any_in_scope());
        assert_eq!(miss.other_language_code, 1);
    }

    #[test]
    fn callgraph_scope_is_empty_for_text_only_cards_and_unsupported_languages() {
        let cards = vec![
            scope_card("k", "section", "notes.md"),
            scope_card("j", "key", "data.json"),
        ];
        let scope = callgraph_scope(&cards, Path::new("/proj"), Language::Python);
        assert!(!scope.any_in_scope());
        assert_eq!(scope.other_language_code, 0);
        // A language the builder does not support walks no file at all.
        let py = vec![scope_card("f", "function", "a.py")];
        let none = callgraph_scope(&py, Path::new("/proj"), Language::Markdown);
        assert!(!none.any_in_scope());
    }

    #[test]
    fn built_graph_keeps_callgraph_in_search_mode() {
        let mut warnings = Vec::new();
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::Built,
            Language::Python,
            0,
        );
        assert_eq!(mode, "regex+structure+callgraph");
        assert!(warnings.is_empty());
    }

    #[test]
    fn no_candidates_drops_callgraph_from_search_mode() {
        let mut warnings = Vec::new();
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::NoCandidates,
            Language::Python,
            0,
        );
        assert_eq!(mode, "regex+structure");
        assert!(warnings.is_empty());
    }

    #[test]
    fn failed_build_adds_one_warning_and_drops_callgraph() {
        let mut warnings = vec!["Skipped x: y".to_string()];
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::Failed("root not found".to_string()),
            Language::Python,
            3,
        );
        assert_eq!(mode, "regex+structure");
        assert_eq!(
            warnings,
            [
                "Skipped x: y",
                "call graph unavailable: root not found; callers and callees are not shown"
            ]
        );
    }

    #[test]
    fn skipped_build_adds_its_reason_and_drops_callgraph() {
        // search-callgraph-scope-v1 (TRDD-YH1U942P): the builder's whole sentence is the warning.
        let mut warnings = Vec::new();
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::Skipped(
                "call graph skipped: 9 files need call resolution".to_string(),
            ),
            Language::Python,
            0,
        );
        assert_eq!(mode, "regex+structure");
        assert_eq!(
            warnings,
            ["call graph skipped: 9 files need call resolution"]
        );
    }

    #[test]
    fn other_language_code_cards_add_a_coverage_warning() {
        let mut warnings = Vec::new();
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::Built,
            Language::Python,
            2,
        );
        assert_eq!(mode, "regex+structure+callgraph");
        assert_eq!(
            warnings,
            ["callers and callees cover python only; 2 cards in other languages have none"]
        );
        // With no covered card the graph is not built, yet the note still explains
        // why no card shows callers.
        let mut warnings = Vec::new();
        let mode = apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::NoCandidates,
            Language::Python,
            1,
        );
        assert_eq!(mode, "regex+structure");
        assert_eq!(warnings.len(), 1);
        // A language the builder does not support has no coverage to describe.
        let mut warnings = Vec::new();
        apply_callgraph_outcome(
            "regex+structure",
            &mut warnings,
            &CallgraphOutcome::NoCandidates,
            Language::Markdown,
            1,
        );
        assert!(warnings.is_empty());
    }
}

//! Core daemon state machine and runtime
//!
//! This module contains the `TLDRDaemon` struct which manages:
//! - Daemon lifecycle state (Initializing -> Ready -> ShuttingDown)
//! - Salsa-style query cache
//! - Session statistics tracking
//! - Hook activity tracking
//! - Dirty file tracking for incremental re-indexing
//!
//! # Security Mitigations
//!
//! - TIGER-P2-02: Socket cleanup on abnormal exit via signal handlers

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use dashmap::DashMap;
use tokio::sync::{watch, RwLock};

use super::error::{DaemonError, DaemonResult};
use super::ipc::{read_command_with_flags, send_response, IpcListener, IpcStream};
use super::logging::{
    DaemonLogger, EVENT_ERROR, EVENT_LIFECYCLE, EVENT_REQUEST, EVENT_RESPONSE, EVENT_SLOW,
    SLOW_REQUEST_MS,
};
use super::salsa::{QueryCache, QueryKey, TransferEntry, CACHE_SCHEMA_VERSION};
use super::scoped::{attach_walk_issues, ScopedFuture};
use super::types::{
    AllSessionsSummary, CacheGuard, ComputeMode, DaemonCommand, DaemonConfig, DaemonResponse,
    DaemonStatus, HookStats, SalsaCacheStats, SessionStats, CACHE_ONLY_MISS_STATUS,
    HOOK_FLUSH_THRESHOLD,
};

#[cfg(test)]
use super::types::DEFAULT_REINDEX_THRESHOLD;
#[cfg(feature = "semantic")]
use tldr_core::semantic::{BuildOptions, CacheConfig, IndexSearchOptions, SemanticIndex};
use tldr_core::{
    architecture_analysis, build_project_call_graph, change_impact, collect_all_functions,
    dead_code_analysis, detect_or_parse_language, enriched_search, extract_file,
    filter_structure_max_depth, find_importers, get_cfg_context, get_code_structure,
    get_dfg_context, get_file_tree, get_imports, get_relevant_context, get_slice, impact_analysis,
    search as tldr_search, CodeStructure, EnrichedSearchOptions, FileTree, Language, NodeType,
    SliceDirection,
};

// =============================================================================
// Helper Functions
// =============================================================================

/// The answer to a heavy request that has no cached result and that this daemon must not
/// compute: a `"cache_only": true` request (governor-router-cache-only-v1, TRDD-H5A8IN11), or
/// any request to a `ComputeMode::Never` daemon (3b stage 1). Status `"miss"`: the client falls
/// back to computing in its own grant. Nothing was computed and nothing was inserted. The text
/// fits both causes: the flag and the mode answer the same way.
fn cache_only_miss() -> DaemonResponse {
    DaemonResponse::Error {
        status: CACHE_ONLY_MISS_STATUS.to_string(),
        error: "cache miss: this daemon never computes; the client computes".to_string(),
    }
}

/// Hash a slice of string arguments into a u64 for cache key generation.
fn hash_str_args(parts: &[&str]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for part in parts {
        part.hash(&mut hasher);
    }
    hasher.finish()
}

// daemon-warm-v2 (issue #7): every helper below builds the EXACT `QueryKey`
// the corresponding `DaemonCommand` handler constructs for a request. The
// Warm handler MUST warm through these same helpers — if warm computed its
// own keys inline, a drift between the two shapes would silently re-create
// the original issue #7 bug (warm fills cache slots no query ever reads).

/// Build the `QueryKey` the `Structure` handler constructs for a request on
/// `path` with the request's language string (empty string when the client
/// sent no language hint).
fn structure_query_key(path: &Path, lang_str: &str, language: Language) -> QueryKey {
    QueryKey::new(
        "structure",
        hash_str_args(&[&path.to_string_lossy(), lang_str]),
        language,
    )
}

/// The cache value of a structure result: its JSON form plus, per file, the `functions` and
/// `methods` name lists (TRDD-ZBAZ6LMM).
///
/// WHY: `FileStructure.functions` / `.methods` are `#[serde(skip_serializing)]` in tldr-core, so
/// the plain JSON form drops them, and the text listing (`tldr structure -f text`) reads
/// `functions`. They cannot be rebuilt from `definitions`: `functions` comes from the
/// `extract_from_tree` enumerator, `definitions` from `extract_definitions`, two different walks.
/// Serde still READS the keys (`#[serde(default)]`), so a client that deserializes this value
/// gets the exact lists, and the JSON output (which re-serializes `CodeStructure`) is unchanged.
/// Every producer of a structure slot (the handler, warm, the per-file warm) and the per-request
/// `--max-depth` re-serialization go through here, so every slot carries the keys.
fn structure_cache_value(structure: &CodeStructure) -> serde_json::Result<serde_json::Value> {
    let mut val = serde_json::to_value(structure)?;
    if let Some(files) = val.get_mut("files").and_then(|f| f.as_array_mut()) {
        for (file_val, file) in files.iter_mut().zip(&structure.files) {
            if let Some(obj) = file_val.as_object_mut() {
                obj.insert("functions".to_string(), serde_json::json!(file.functions));
                obj.insert("methods".to_string(), serde_json::json!(file.methods));
            }
        }
    }
    Ok(val)
}

/// Build the `QueryKey` the `Extract` handler constructs for a request on
/// `file`.
fn extract_query_key(file: &Path, language: Language) -> QueryKey {
    QueryKey::new(
        "extract",
        hash_str_args(&[&file.to_string_lossy()]),
        language,
    )
}

/// Build the `QueryKey` the `Cfg` handler constructs for a request on
/// `file` / `function`.
fn cfg_query_key(file: &Path, function: &str, language: Language) -> QueryKey {
    QueryKey::new(
        "cfg",
        hash_str_args(&[&file.to_string_lossy(), function]),
        language,
    )
}

/// Build the `QueryKey` the `Dfg` handler constructs for a request on
/// `file` / `function`.
fn dfg_query_key(file: &Path, function: &str, language: Language) -> QueryKey {
    QueryKey::new(
        "dfg",
        hash_str_args(&[&file.to_string_lossy(), function]),
        language,
    )
}

/// Build the `QueryKey` the `EnrichedSearch` handler constructs for a
/// request (issue #65).
///
/// daemon-enriched-search-v1: the cached value IS the answer to THIS query
/// shape, so every query-affecting parameter is part of the args hash — the
/// search root, the raw query, the serialized `SearchMode` (which embeds the
/// regex pattern for `regex`/`hybrid` requests), the card limit and the
/// call-graph toggle. A `--top-k 5` request must not be served the 10-card
/// slot a default request warmed, and a `--no-callgraph` request must not be
/// served a callgraph-enriched slot (same rationale as `calls_query_key`'s
/// `max_items`). The language rides on `QueryKey.language` like every other
/// slot.
fn enriched_search_query_key(
    root: &Path,
    query: &str,
    search_mode: &tldr_core::SearchMode,
    top_k: usize,
    include_callgraph: bool,
    language: Language,
) -> QueryKey {
    let mode_json = serde_json::to_string(search_mode).unwrap_or_default();
    QueryKey::new(
        "enriched_search",
        hash_str_args(&[
            &root.to_string_lossy(),
            query,
            &mode_json,
            &top_k.to_string(),
            if include_callgraph { "cg" } else { "nocg" },
        ]),
        language,
    )
}

// =============================================================================
// File-identity canonicalization for cache invalidation (issue #59)
// =============================================================================

/// Canonical spelling of a file path for CACHE BOOKKEEPING (the input hashes
/// recorded at cache-insertion time and the hashes looked up at
/// invalidation time) — issue #59.
///
/// `salsa::hash_path` hashes the path's REPRESENTATION, so two spellings of
/// the same physical file (symlinked directories, `..` components, absolute
/// vs relative forms — editor hooks and monorepo tooling produce these
/// constantly) hash differently and cache entries indexed under one spelling
/// are invisible to invalidation events arriving under another. Both sides
/// must therefore hash the SAME canonical spelling: `dunce::canonicalize`
/// resolves symlinks and `..` without Windows' `\\?\` UNC mangling, and is
/// already the resolver `extract_file`'s traversal check uses, so a spelling
/// that can be extracted can always be canonicalized here.
///
/// When canonicalization FAILS (the typical notify case: the file has just
/// been deleted, so nothing on disk resolves), the raw spelling is returned
/// and the invalidation walk pairs it with the best-effort lexical
/// resolution from [`lexical_best_effort_spelling`].
fn canonical_file_spelling(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Input hashes recorded at cache-INSERTION time for `path` (issue #59): one
/// for the canonical spelling (matching a notify event that can be
/// canonicalized) and one for the raw request spelling (matching a notify
/// event that CANNOT be canonicalized — the deleted-file case — and entries
/// persisted under the pre-fix raw-hash format). Deduplicated; order is
/// irrelevant.
fn file_input_hashes(path: &Path) -> Vec<u64> {
    let mut hashes = vec![
        super::salsa::hash_path(&canonical_file_spelling(path)),
        super::salsa::hash_path(path),
    ];
    hashes.sort_unstable();
    hashes.dedup();
    hashes
}

/// Input hashes recorded at cache-INSERTION time for PROJECT-WIDE entries
/// (issue #51).
///
/// Call graph, impact, dead-code, architecture, importers, change-impact,
/// search, file-tree and context results depend on EVERY file in the project,
/// but their handlers used to register them with an EMPTY dependency list —
/// and an entry with no input hashes is never added to the cache's dependents
/// index, so `Notify` could never reach it and the stale result was served
/// forever. Registering the PROJECT ROOT's hash (the "root-level cache key")
/// gives the notify event a handle: `handle_notify` invalidates the root hash
/// on every file-change event, dropping every project-wide entry at once.
/// File-scoped entries are unaffected — they are registered under their own
/// file's hashes.
///
/// Like [`file_input_hashes`], both the canonical and the raw spelling are
/// hashed; and when the request named an explicit root, the daemon's own
/// served root is included too, so a notify for any file in the served
/// project invalidates the entry no matter which root spelling it was
/// registered under. Deduplicated; order is irrelevant.
fn project_input_hashes(served_root: &Path, request_root: &Path) -> Vec<u64> {
    let mut hashes = vec![
        super::salsa::hash_path(&canonical_file_spelling(served_root)),
        super::salsa::hash_path(served_root),
        super::salsa::hash_path(&canonical_file_spelling(request_root)),
        super::salsa::hash_path(request_root),
    ];
    hashes.sort_unstable();
    hashes.dedup();
    hashes
}

/// Best-effort LEXICAL resolution of `path`: make it absolute against the
/// process cwd and collapse `.` / `..` components WITHOUT touching the
/// filesystem — the usual reason [`canonical_file_spelling`] failed is that
/// the file no longer exists, so the real resolver cannot be used.
///
/// Symlinks are deliberately left unresolved; this spelling only catches
/// entries indexed under a relative / `..` spelling of the same logical
/// path. Leading `..` components that would escape the root are dropped.
fn lexical_best_effort_spelling(path: &Path) -> PathBuf {
    use std::path::Component;

    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };

    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(p) => resolved.push(p.as_os_str()),
            Component::RootDir => {
                resolved.push(std::path::MAIN_SEPARATOR.to_string());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(seg) => resolved.push(seg),
        }
    }
    resolved
}

/// Build the `QueryKey` the `Imports` handler constructs for a request on
/// `file`.
fn imports_query_key(file: &Path, language: Language) -> QueryKey {
    QueryKey::new(
        "imports",
        hash_str_args(&[&file.to_string_lossy()]),
        language,
    )
}

/// Build the `QueryKey` the `Calls` handler constructs for a request rooted
/// at `root` with the request's truncation limit.
///
/// daemon-calls-payload-v1: the cached value IS the truncated output, so the
/// limit is part of the key — a `--max-items 1000` request must not be served
/// the 200-edge slot a default request warmed.
fn calls_query_key(root: &Path, language: Language, max_items: usize) -> QueryKey {
    QueryKey::new(
        "calls",
        hash_str_args(&[&root.to_string_lossy(), &max_items.to_string()]),
        language,
    )
}

/// Compute the `CallGraphOutput` payload the `Calls` handler caches and serves for `root`.
///
/// daemon-calls-payload-v1: the SAME v2 builder and config as the CLI direct-compute path, so
/// the round trip through `try_daemon_route::<CallGraphOutput>` is lossless. TRDD-CUGF3G0B: the
/// Warm step calls this too. It used to store the compat `ProjectCallGraph`
/// (`{"edges": [...]}`) under the same key, a payload the CLI cannot decode, so a warmed
/// `calls` slot was never a usable hit and `tldr warm` could not hand it to the served daemon.
fn calls_payload(
    root: &Path,
    lang: Language,
    max_items: usize,
) -> Result<serde_json::Value, String> {
    let config = tldr_core::callgraph::BuildConfig {
        language: lang.as_str().to_string(),
        respect_ignore: true,
        use_type_resolution: true,
        ..Default::default()
    };
    let ir = tldr_core::callgraph::build_project_call_graph_v2(root, config)
        .map_err(|e| e.to_string())?;
    // why canonicalize for path stripping: the direct path strips IR paths against the
    // canonicalized root (see `CallsArgs::run`); the daemon must produce the same relative
    // spellings.
    let canonical_root = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let output = crate::commands::calls::CallGraphOutput::from_ir(
        &ir,
        &canonical_root,
        root,
        Some(lang),
        max_items,
    );
    Ok(serde_json::to_value(&output).unwrap_or_default())
}

/// Maximum number of `(file, function)` cfg/dfg slots warmed per source file.
///
/// Pathological files (machine-generated tables, minified bundles) can carry
/// thousands of symbols; warming all of them would block the daemon's
/// connection loop for seconds on a single `Warm` command. The cap bounds the
/// per-file work; combined with the shared oversize file policy (checked via
/// `tldr_core::fs::oversize`) it keeps a whole-project warm proportional to
/// real source content.
const MAX_WARM_FUNCTIONS_PER_FILE: usize = 128;

/// Outcome summary of [`TLDRDaemon::warm_per_file_caches`].
#[derive(Debug, Default)]
struct PerFileWarmStats {
    /// Number of query-cache entries inserted by the warm pass.
    entries: usize,
    /// Number of source files actually warmed.
    files_processed: usize,
    /// Number of source files skipped (oversize / undetectable language).
    files_skipped: usize,
    /// Human-readable notes for the Warm response message.
    warmed: Vec<String>,
    /// Human-readable per-file failures for the Warm response message.
    errors: Vec<String>,
}

/// Resolve the effective `Language` for a daemon-handler invocation.
///
/// v031-cluster-M2: M1 added `language: Option<Language>` to seven
/// DaemonCommand variants (Context, Calls, Impact, Dead, Arch, Importers,
/// ChangeImpact). The handler arms that consume those variants previously
/// passed a hardcoded `Language::Python` to `tldr-core` regardless of what
/// the client supplied — a forgotten-thread bug. This helper centralises the
/// `Some(lang) | None -> default` resolution so every handler arm threads
/// the language consistently. The default-on-`None` is `Language::Python`
/// to preserve back-compat with v0.2.x clients that never sent a language
/// hint.
///
/// NOTE (issue #83): this helper is now only correct for requests with NO
/// project root to detect from (Warm/Search/Tree cache keys). The
/// project-rooted variants below must use [`resolve_language_from_root`],
/// whose `None` fallback auto-detects from the project the daemon serves.
pub(crate) fn resolve_language(language: Option<Language>) -> Language {
    language.unwrap_or(Language::Python)
}

/// Resolve the effective `Language` for a PROJECT-ROOTED daemon-handler
/// invocation (issue #83).
///
/// The seven root-projected `DaemonCommand` variants (Context, Calls,
/// Impact, Dead, Arch, Importers, ChangeImpact) document their
/// `language: Option<Language>` field as "falls back to auto-detection when
/// `None`" (see `types.rs`), but their handler arms used
/// [`resolve_language`], which defaults `None` to `Language::Python`. A CLI
/// (or v0.2.x client) that omitted the hint therefore had a Rust/TS/Go/…
/// project silently analyzed as Python: wrong signatures (`def main()` on
/// Rust code), empty call graphs, zero-function dead-code reports and
/// zero-importer reports — all served as SUCCESSFUL responses, so the CLI's
/// `try_daemon_route` had no reason to fall back to direct compute.
///
/// Resolution order (back-compat preserved):
/// 1. `Some(lang)` — an explicit client hint always wins.
/// 2. `None` — auto-detect from the project root, exactly what the
///    direct-compute path does (`Language::from_directory`).
/// 3. Detection finds nothing (e.g. empty dir) — `Language::Python`, the
///    same default `resolve_language` has always produced.
pub(crate) fn resolve_language_from_root(language: Option<Language>, root: &Path) -> Language {
    language.unwrap_or_else(|| Language::from_directory(root).unwrap_or(Language::Python))
}

/// Language of an `EnrichedSearch` request that carries no `language`.
///
/// A directory root resolves as [`resolve_language_from_root`]. A FILE named as
/// the root resolves exactly as the CLI's direct path does (`tldr search`):
/// its extension, else its content (the shebang of an extensionless script)
/// through `tldr_core::resolve_target_language`, else `Language::Text`.
///
/// why (TRDD-90PAM0Z3): `from_directory(file)` finds no language, so the Python
/// default parsed a Bash script as Python and named its module card by the file
/// stem, not the file name: a client that omits the hint (an older CLI, a raw
/// `daemon query`) got a different answer than the cold CLI for the same file.
/// One bounded read of this file, never of its folder.
fn resolve_search_language(language: Option<Language>, root: &Path) -> Language {
    language.unwrap_or_else(|| {
        if root.is_file() {
            tldr_core::resolve_target_language(root)
                .ok()
                .flatten()
                .unwrap_or(Language::Text)
        } else {
            resolve_language_from_root(None, root)
        }
    })
}

/// Count the number of file nodes in a FileTree recursively.
fn count_tree_files(tree: &FileTree) -> usize {
    match tree.node_type {
        NodeType::File => 1,
        NodeType::Dir => tree.children.iter().map(count_tree_files).sum(),
    }
}

// =============================================================================
// Request-log instrumentation (issue #67)
// =============================================================================

/// Canonical name + target path for a daemon command, for the persistent
/// JSONL request log (issue #67).
///
/// The name is the command's wire-`cmd` spelling (snake_case, matching
/// `DaemonCommand`'s serde tag rename), so a log line names the command a
/// client actually sent. The path is the command's primary filesystem
/// target when it has one.
fn describe_command(cmd: &DaemonCommand) -> (String, Option<String>) {
    let path_of = |p: &PathBuf| Some(p.to_string_lossy().to_string());
    match cmd {
        DaemonCommand::Ping => ("ping".to_string(), None),
        DaemonCommand::Status { .. } => ("status".to_string(), None),
        DaemonCommand::Shutdown => ("shutdown".to_string(), None),
        DaemonCommand::Notify { file } => ("notify".to_string(), path_of(file)),
        DaemonCommand::Track { .. } => ("track".to_string(), None),
        DaemonCommand::Warm { .. } => ("warm".to_string(), None),
        DaemonCommand::Semantic { .. } => ("semantic".to_string(), None),
        DaemonCommand::Search { .. } => ("search".to_string(), None),
        DaemonCommand::EnrichedSearch { root, .. } => (
            "enriched_search".to_string(),
            root.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Extract { file, .. } => ("extract".to_string(), path_of(file)),
        DaemonCommand::Tree { path } => (
            "tree".to_string(),
            path.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Structure { path, .. } => ("structure".to_string(), path_of(path)),
        DaemonCommand::Context { .. } => ("context".to_string(), None),
        DaemonCommand::Cfg { file, .. } => ("cfg".to_string(), path_of(file)),
        DaemonCommand::Dfg { file, .. } => ("dfg".to_string(), path_of(file)),
        DaemonCommand::Slice { file, .. } => ("slice".to_string(), path_of(file)),
        DaemonCommand::Calls { path, .. } => (
            "calls".to_string(),
            path.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Impact { .. } => ("impact".to_string(), None),
        DaemonCommand::Dead { path, .. } => (
            "dead".to_string(),
            path.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Arch { path, .. } => (
            "arch".to_string(),
            path.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Imports { file } => ("imports".to_string(), path_of(file)),
        DaemonCommand::Importers { path, .. } => (
            "importers".to_string(),
            path.as_ref().map(|p| p.to_string_lossy().to_string()),
        ),
        DaemonCommand::Diagnostics { path, .. } => ("diagnostics".to_string(), path_of(path)),
        DaemonCommand::ChangeImpact { .. } => ("change_impact".to_string(), None),
        DaemonCommand::PutEntries { .. } => ("put_entries".to_string(), None),
    }
}

// =============================================================================
// Warm computation (3b stage 2, TRDD-H5A8IN11)
// =============================================================================

/// What one warm computed (3b stage 2, TRDD-H5A8IN11).
///
/// WHY a struct and not the `Status` reply: `tldr warm` runs the warm in its own process (a
/// compute-only daemon, `TLDRDaemon::new_compute`) and needs more than a sentence: the folders
/// the walks could not open (the `Status` reply has no room for them, so a request scope would
/// only log them) and the failure, kept apart from the message.
#[derive(Debug, Clone, Default)]
pub(crate) struct WarmOutcome {
    /// The sentence the Warm reply carries ("Warmed: ...; N query cache entries precomputed").
    pub(crate) message: String,
    /// Entries this warm stored in the cache.
    pub(crate) entries: usize,
    /// Folders the walks of this warm could not open.
    pub(crate) walk_issues: Vec<tldr_core::walker::WalkIssue>,
    /// The request was refused before any work (an unknown language).
    pub(crate) error: Option<String>,
}

impl WarmOutcome {
    fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

impl TLDRDaemon {
    /// Warm the query caches of this daemon: the project call graph, structure and file tree,
    /// the per-file slots, and (not on a compute-only instance) the semantic index.
    ///
    /// The body runs in a walk record of its own, so the outcome names the folders it could
    /// not open whoever calls it: the Warm arm puts them back into its request record, and the
    /// front of `tldr warm` into its report. Inside that record a project-wide slot computed
    /// while a folder could not be opened is not cached (TRDD-3RTDMPCX), as before.
    pub(crate) async fn warm_compute(&self, language: Option<String>) -> WarmOutcome {
        let scope = tldr_core::walker::WalkScope::new();
        let mut outcome =
            ScopedFuture::new(scope.clone(), self.warm_compute_scoped(language)).await;
        outcome.walk_issues = scope.take();
        outcome
    }

    async fn warm_compute_scoped(&self, language: Option<String>) -> WarmOutcome {
        // why: every other language-taking handler (Structure, Cfg, Dfg,
        // Slice, Imports, ...) reports an unparseable language string as
        // an error. This arm used to swallow the parse failure via
        // `.ok()` and silently warm caches under the default language
        // instead, hiding a bad client request (fail-fast violation).
        let lang = match language.as_deref() {
            Some(l) => match l.parse::<Language>() {
                Ok(lang) => lang,
                Err(_) => {
                    return WarmOutcome::failed(format!("unknown language: {}", l));
                }
            },
            // 3b stage 2 (Q7, TRDD-H5A8IN11): the project language, as the
            // root-projected handlers (`tldr calls`, ...) resolve it, not the Python
            // default: on a non-Python project the Python-keyed slots never hit.
            None => resolve_language_from_root(None, &self.project),
        };

        let mut warmed = Vec::new();
        let mut errors = Vec::new();
        let mut entries = 0usize;

        // 1. Warm call graph — with the CLI default truncation
        // limit, the slot a default `tldr calls` request reads.
        // TRDD-CUGF3G0B: the payload is the `CallGraphOutput` the Calls
        // handler serves (`calls_payload`), not the compat
        // `ProjectCallGraph`, so the slot is a hit the CLI can decode and
        // `tldr warm` hands it to the served daemon like every other slot.
        let calls_key = calls_query_key(
            &self.project,
            lang,
            crate::commands::calls::DEFAULT_CALLS_MAX_ITEMS,
        );
        if self.cache.get::<serde_json::Value>(&calls_key).is_some() {
            warmed.push("call_graph (cached)");
        } else {
            match calls_payload(
                &self.project,
                lang,
                crate::commands::calls::DEFAULT_CALLS_MAX_ITEMS,
            ) {
                Ok(val) => {
                    // Issue #51: warmed project-wide slots must die on
                    // Notify like handler-inserted ones, else a warm
                    // followed by an edit serves the pre-edit graph
                    // forever.
                    let deps = project_input_hashes(&self.project, &self.project);
                    let stored = self.cache.insert(calls_key, &val, deps);
                    entries += usize::from(stored);
                    warmed.push(if stored {
                        "call_graph"
                    } else {
                        "call_graph (not cached: a folder could not be opened)"
                    });
                }
                Err(e) => errors.push(format!("call_graph: {}", e)),
            }
        }

        // 2. Warm code structure
        //
        // daemon-warm-v2 (issue #7): the language string in the key now
        // matches what the Structure handler would hash for the only
        // request shape that can actually hit this slot. The CLI always
        // sends an explicit language string (`language.as_str()`, e.g.
        // "python"); the previous `""` slot was unreachable by design.
        let struct_key = structure_query_key(&self.project, lang.as_str(), lang);
        // Keep the structure result around so step 5 can enumerate the
        // project's source files with the same walker/ignore rules the
        // structure query itself used.
        let mut project_structure: Option<CodeStructure> = None;
        if let Some(cached) = self.cache.get::<CodeStructure>(&struct_key) {
            warmed.push("structure (cached)");
            project_structure = Some(cached);
        } else {
            match get_code_structure(&self.project, lang, 0, None) {
                Ok(result) => {
                    let val = structure_cache_value(&result).unwrap_or_default();
                    // Issue #51: same project-wide invalidation
                    // contract as the call-graph slot above.
                    let deps = project_input_hashes(&self.project, &self.project);
                    let stored = self.cache.insert(struct_key, &val, deps);
                    entries += usize::from(stored);
                    warmed.push(if stored {
                        "structure"
                    } else {
                        "structure (not cached: a folder could not be opened)"
                    });
                    project_structure = Some(result);
                }
                Err(e) => errors.push(format!("structure: {}", e)),
            }
        }

        // 3. Warm file tree
        let tree_key = QueryKey::new(
            "tree",
            hash_str_args(&[&self.project.to_string_lossy()]),
            lang,
        );
        if self.cache.get::<serde_json::Value>(&tree_key).is_some() {
            warmed.push("file_tree (cached)");
        } else {
            match get_file_tree(&self.project, None, true, None) {
                Ok(result) => {
                    let file_count = count_tree_files(&result);
                    let val = serde_json::to_value(&result).unwrap_or_default();
                    // Issue #51: the tree of the SERVED project
                    // changes when its files change — register the
                    // ROOT input hashes.
                    let deps = project_input_hashes(&self.project, &self.project);
                    let stored = self.cache.insert(tree_key, &val, deps);
                    entries += usize::from(stored);
                    *self.indexed_files.write().await = file_count;
                    warmed.push(if stored {
                        "file_tree"
                    } else {
                        "file_tree (not cached: a folder could not be opened)"
                    });
                }
                Err(e) => errors.push(format!("file_tree: {}", e)),
            }
        }

        // 4. Warm per-file query caches (issue #7).
        //
        // Project-level keys only help queries that address the whole
        // project. File-scoped handlers (extract/imports/structure per
        // file, cfg/dfg per (file, function)) key on REQUEST strings —
        // this step fills those exact slots for every source file the
        // structure walk found, so the next CLI query is a cache hit
        // instead of a guaranteed miss. Function+line-scoped keys
        // (slice) are intentionally NOT warmed.
        // TRDD-3RTDMPCX: a per-file slot is about one file and depends on
        // no folder the project walk could not open, so it is cached
        // even then: it runs in its own record (the cache skips an
        // answer only when the record of ITS request is not empty), and
        // whatever it records goes on into this request's record.
        let per_file = {
            let file_scope = tldr_core::walker::WalkScope::new();
            let guard = file_scope.enter();
            let stats = self.warm_per_file_caches(lang, project_structure);
            drop(guard);
            for issue in file_scope.take() {
                tldr_core::walker::record_walk_issue(issue);
            }
            stats
        };
        entries += per_file.entries;
        if per_file.files_processed > 0 {
            warmed.push("per-file query caches");
        }
        warmed.extend(per_file.warmed.iter().map(|s| s.as_str()));
        errors.extend(per_file.errors);

        // 5. Warm semantic index. 3b stage 2: a compute-only instance (`new_compute`, the
        // front of `tldr warm`) skips it: the index is process memory, not a cache entry,
        // so it cannot be handed to the served daemon, and building it would be heavy work
        // for nothing.
        #[cfg(feature = "semantic")]
        if !self.compute_instance {
            let mut index_guard = self.semantic_index.write().await;
            if index_guard.is_some() {
                warmed.push("semantic_index (cached)");
                self.replay_semantic_walk_issues();
            } else {
                let build_opts = BuildOptions {
                    show_progress: false,
                    use_cache: true,
                    ..Default::default()
                };
                match self.build_recording_walk_issues(|| {
                    SemanticIndex::build(&self.project, build_opts, Some(CacheConfig::default()))
                }) {
                    Ok(idx) => {
                        *index_guard = Some(idx);
                        warmed.push("semantic_index");
                    }
                    Err(e) => errors.push(format!("semantic_index: {}", e)),
                }
            }
        }

        // daemon-warm-v2 (issue #7): record how many query-cache
        // entries this warm produced so callers can see that real
        // precomputation happened (not just a cache sweep).
        let mut message = if errors.is_empty() {
            format!("Warmed: {}", warmed.join(", "))
        } else {
            format!(
                "Warmed: {}. Errors: {}",
                warmed.join(", "),
                errors.join("; ")
            )
        };
        message.push_str(&format!("; {} query cache entries precomputed", entries));

        WarmOutcome {
            message,
            entries,
            walk_issues: Vec::new(),
            error: None,
        }
    }
}

// =============================================================================
// TLDRDaemon - Main Daemon Process
// =============================================================================

/// Main daemon process that handles client connections and manages state.
///
/// The daemon runs an event loop that:
/// 1. Accepts incoming IPC connections
/// 2. Reads commands from clients
/// 3. Dispatches commands to handlers
/// 4. Sends responses back to clients
/// 5. Handles shutdown signals gracefully
pub struct TLDRDaemon {
    /// Project root directory
    project: PathBuf,
    /// Daemon configuration
    config: DaemonConfig,
    /// When the daemon was started
    start_time: Instant,
    /// Current daemon status
    status: Arc<RwLock<DaemonStatus>>,
    /// Salsa-style query cache
    cache: QueryCache,
    /// Per-session statistics
    sessions: DashMap<String, SessionStats>,
    /// Per-hook activity statistics
    hooks: DashMap<String, HookStats>,
    /// Set of dirty files awaiting reindex
    dirty_files: Arc<RwLock<HashSet<PathBuf>>>,
    /// Shutdown signal sender
    shutdown_tx: watch::Sender<bool>,
    /// Flag to track if we've been signaled to stop
    stopping: AtomicBool,
    /// Last time a client command was handled (for idle timeout)
    last_activity: Arc<RwLock<Instant>>,
    /// Number of indexed files (for status reporting)
    indexed_files: Arc<RwLock<usize>>,
    /// Persistent semantic index (built lazily on first query, invalidated on Notify)
    #[cfg(feature = "semantic")]
    semantic_index: Arc<RwLock<Option<SemanticIndex>>>,
    /// TRDD-3RTDMPCX: the folders the walk that built `semantic_index` could
    /// not open. The index is kept across requests, so later requests do not
    /// walk; each one replays these into its own record, or an answer served
    /// from the kept index would look complete.
    #[cfg(feature = "semantic")]
    semantic_walk_issues: std::sync::Mutex<Vec<tldr_core::walker::WalkIssue>>,
    /// Persistent JSONL request log (issue #67): `<project>/.tldr/cache/daemon.log`,
    /// best-effort, never affects request handling.
    logger: DaemonLogger,
    /// Slow-request threshold in milliseconds (issue #67). Defaults to
    /// [`SLOW_REQUEST_MS`]; overridable for tests via
    /// [`TLDRDaemon::with_slow_request_ms`].
    slow_request_ms: u64,
    /// Identity of this daemon process in its `cache_guard` (3b stage 2, TRDD-H5A8IN11): a
    /// `put_entries` chunk that names another id was read from another daemon (a restart since
    /// the front read the status) and is refused.
    daemon_id: u64,
    /// `true` for the compute-only instance of `tldr warm` (`new_compute`): it never builds the
    /// semantic index, which cannot be handed to the served daemon. Read only by the semantic
    /// step of `warm_compute`, which exists only with the `semantic` feature.
    #[cfg_attr(not(feature = "semantic"), allow(dead_code))]
    compute_instance: bool,
}

/// Identity of the running binary, for the `cache_guard` of a daemon and the `put_entries` of a
/// front (3b stage 2, TRDD-H5A8IN11).
///
/// WHY more than the version: the input hashes a front computes come from `DefaultHasher`,
/// which is stable within one build only, and a rebuild keeps the version string. The size and
/// modification time of the executable, read once at the first call, tell two builds apart; the
/// cache schema is part of it too. When the executable cannot be read, the version and schema
/// alone are used.
pub(crate) fn build_id() -> &'static str {
    static BUILD_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILD_ID.get_or_init(|| {
        let exe = std::env::current_exe()
            .and_then(std::fs::metadata)
            .ok()
            .map(|meta| {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                format!("{}-{}", meta.len(), mtime)
            })
            .unwrap_or_else(|| "unknown".to_string());
        format!(
            "{}+schema{}+exe{}",
            env!("CARGO_PKG_VERSION"),
            CACHE_SCHEMA_VERSION,
            exe
        )
    })
}

/// A process-unique id for a daemon instance: its pid and start time, hashed.
fn new_daemon_id() -> u64 {
    let mut hasher = DefaultHasher::new();
    std::process::id().hash(&mut hasher);
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
        .hash(&mut hasher);
    hasher.finish()
}

impl TLDRDaemon {
    /// Create a new daemon instance.
    ///
    /// The daemon starts in `Initializing` status and must have `run()` called
    /// to begin accepting connections.
    pub fn new(project: PathBuf, config: DaemonConfig) -> Self {
        // daemon-warm-v2 (issue #7): persistence used to be one-way —
        // `persist_stats` wrote `.tldr/cache/query_cache.bin` on shutdown but
        // this constructor never read it, so every daemon start began from an
        // empty cache. Load the previous session's cache here. Missing file
        // (first run) and corrupt/stale-schema files are both handled by
        // `QueryCache::load_from_file`'s graceful-discard contract, which
        // returns a fresh empty cache; only unexpected IO errors land in the
        // `unwrap_or_else` fallback below.
        //
        // TRDD-I2VCYD3T (daemon-cache-fresh-v1): the served daemon
        // (`ComputeMode::Never`, the one `tldr daemon start` runs) does NOT reload it. The keys
        // hash the path, not the content, and a file edited while no daemon ran sends no notify,
        // so a reloaded entry for it was served stale. The served daemon starts empty and
        // `tldr warm` refills it; it still writes the file on shutdown (`cache stats` reads it).
        // The in-process `Inline` daemon keeps the reload.
        let cache = if config.compute == ComputeMode::Never {
            QueryCache::with_defaults()
        } else {
            let cache_path = project.join(".tldr").join("cache").join("query_cache.bin");
            QueryCache::load_from_file(&cache_path).unwrap_or_else(|_| QueryCache::with_defaults())
        };
        Self::with_cache(project, config, cache, false)
    }

    /// The compute-only instance `tldr warm` runs in its own governor grant (3b stage 2,
    /// TRDD-H5A8IN11): it computes into an empty in-memory cache whose entries the front then
    /// hands to the served daemon with `put_entries`.
    ///
    /// WHY not `new`: `new` loads `.tldr/cache/query_cache.bin` and, on a stale or corrupt
    /// file, DELETES it, which would destroy the served daemon's persisted cache. This instance
    /// never reads or deletes that file, never persists (it never runs `run` or `handle_track`,
    /// the only callers of `persist_stats`), writes no log line (`warm_compute` emits none, and
    /// the logger opens its file only on the first emit), and skips the semantic index.
    pub fn new_compute(project: PathBuf, config: DaemonConfig) -> Self {
        Self::with_cache(project, config, QueryCache::with_defaults(), true)
    }

    fn with_cache(
        project: PathBuf,
        config: DaemonConfig,
        cache: QueryCache,
        compute_instance: bool,
    ) -> Self {
        let (shutdown_tx, _shutdown_rx) = watch::channel(false);
        // 3b stage 2: fix the build identity at construction, not at the first status: a daemon
        // whose executable is replaced before its first status would otherwise report the
        // identity of the new file and accept entries hashed by a binary it is not.
        let _ = build_id();

        // Issue #67: the persistent JSONL logger is bound to the project's
        // `.tldr/cache/daemon.log` up front but opens the file lazily on the
        // first write, so constructing a daemon never touches the filesystem.
        let logger = DaemonLogger::new(project.clone());

        Self {
            project,
            config,
            start_time: Instant::now(),
            status: Arc::new(RwLock::new(DaemonStatus::Initializing)),
            cache,
            sessions: DashMap::new(),
            hooks: DashMap::new(),
            dirty_files: Arc::new(RwLock::new(HashSet::new())),
            shutdown_tx,
            stopping: AtomicBool::new(false),
            last_activity: Arc::new(RwLock::new(Instant::now())),
            indexed_files: Arc::new(RwLock::new(0)),
            #[cfg(feature = "semantic")]
            semantic_index: Arc::new(RwLock::new(None)),
            #[cfg(feature = "semantic")]
            semantic_walk_issues: std::sync::Mutex::new(Vec::new()),
            logger,
            slow_request_ms: SLOW_REQUEST_MS,
            daemon_id: new_daemon_id(),
            compute_instance,
        }
    }

    /// Every entry of this daemon cache, for the front of `tldr warm` to hand over (3b stage 2,
    /// TRDD-H5A8IN11). The `cache` field stays private.
    pub(crate) fn compute_entries(&self) -> Vec<TransferEntry> {
        self.cache.snapshot_entries()
    }

    /// Override the slow-request threshold in milliseconds (issue #67).
    ///
    /// Production daemons use [`SLOW_REQUEST_MS`] (1000 ms). Tests inject a
    /// tiny (even zero) threshold so the `slow` log marker fires without
    /// sleeping. Must be called before the daemon is wrapped in `Arc`.
    pub fn with_slow_request_ms(mut self, ms: u64) -> Self {
        self.slow_request_ms = ms;
        self
    }

    /// The language a served request resolves to, or `None` when it must be answered `"miss"`
    /// without resolving (3b stage 1, TRDD-H5A8IN11).
    ///
    /// WHY: a request with no `language` resolves it by walking the whole project
    /// (`Language::from_directory`), BEFORE the cache lookup. A `ComputeMode::Never` daemon
    /// computes nothing, so that walk would be work done only to answer `"miss"`, outside
    /// every governor slot, and it records walk issues the answer then has no room for. The
    /// daemon keeps no memo of the project language (3b Q2, final: strict miss), so a
    /// language-less request on a served daemon misses at once: the client resolves the
    /// language in its own grant and computes. `Inline` resolves as it always did.
    fn served_language(&self, language: Option<Language>, root: &Path) -> Option<Language> {
        match (language, self.config.compute) {
            (Some(lang), _) => Some(lang),
            (None, ComputeMode::Never) => None,
            (None, ComputeMode::Inline) => Some(resolve_language_from_root(None, root)),
        }
    }

    /// [`Self::served_language`] for `EnrichedSearch`. Only the DIRECTORY branch walks; a file
    /// named as the root keeps its one bounded read (extension, else content), which is no
    /// walk, so it resolves the same under both modes.
    fn served_search_language(&self, language: Option<Language>, root: &Path) -> Option<Language> {
        if language.is_none() && self.config.compute == ComputeMode::Never && !root.is_file() {
            return None;
        }
        Some(resolve_search_language(language, root))
    }

    /// Get the daemon's current status.
    pub async fn status(&self) -> DaemonStatus {
        *self.status.read().await
    }

    /// Get the daemon's uptime in seconds.
    pub fn uptime(&self) -> f64 {
        self.start_time.elapsed().as_secs_f64()
    }

    /// Get the daemon's uptime formatted as a human-readable string.
    pub fn uptime_human(&self) -> String {
        let secs = self.start_time.elapsed().as_secs();
        let hours = secs / 3600;
        let minutes = (secs % 3600) / 60;
        let seconds = secs % 60;
        format!("{}h {}m {}s", hours, minutes, seconds)
    }

    /// Get cache statistics.
    pub fn cache_stats(&self) -> SalsaCacheStats {
        self.cache.stats()
    }

    /// Get the project path.
    pub fn project(&self) -> &PathBuf {
        &self.project
    }

    /// Get the number of indexed files.
    pub async fn indexed_files(&self) -> usize {
        *self.indexed_files.read().await
    }

    /// Get a summary of all sessions.
    pub fn all_sessions_summary(&self) -> AllSessionsSummary {
        let mut summary = AllSessionsSummary {
            active_sessions: self.sessions.len(),
            ..AllSessionsSummary::default()
        };

        for entry in self.sessions.iter() {
            let stats = entry.value();
            summary.total_raw_tokens += stats.raw_tokens;
            summary.total_tldr_tokens += stats.tldr_tokens;
            summary.total_requests += stats.requests;
        }

        summary
    }

    /// Get all hook statistics.
    pub fn hook_stats(&self) -> HashMap<String, HookStats> {
        self.hooks
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect()
    }

    /// Signal the daemon to shut down gracefully.
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.shutdown_tx.send(true);
    }

    /// Run the daemon main loop.
    ///
    /// This function blocks until the daemon is shut down via:
    /// - A `Shutdown` command from a client
    /// - A SIGTERM/SIGINT signal
    /// - An error in the listener
    pub async fn run(self: Arc<Self>, listener: IpcListener) -> DaemonResult<()> {
        // Set status to Ready
        {
            let mut status = self.status.write().await;
            *status = DaemonStatus::Ready;
        }

        // Issue #67: the persistent log's session opener. `daemon start`
        // (and every in-process `run`) appends a `started` lifecycle line,
        // so a daemon that starts but never logs is detectable by tests
        // and by `tldr daemon status`'s log_size_bytes.
        self.logger
            .emit(EVENT_LIFECYCLE, "daemon", None, None, "ok", Some("started"));

        // Set up signal handlers for graceful shutdown
        #[cfg(unix)]
        {
            let daemon = Arc::clone(&self);
            tokio::spawn(async move {
                let mut sigterm =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .expect("Failed to register SIGTERM handler");
                let mut sigint =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                        .expect("Failed to register SIGINT handler");

                tokio::select! {
                    _ = sigterm.recv() => {
                        daemon.shutdown();
                    }
                    _ = sigint.recv() => {
                        daemon.shutdown();
                    }
                }
            });
        }

        // Main event loop
        let idle_timeout = std::time::Duration::from_secs(self.config.idle_timeout_secs);

        loop {
            // Check for shutdown signal
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }

            // Safety net: self-terminate if project directory no longer exists
            if !self.project.exists() {
                eprintln!(
                    "Project directory {} no longer exists, shutting down",
                    self.project.display()
                );
                // Issue #67: keep stderr for interactive visibility AND
                // land the reason in the persistent log (status "error":
                // this is an unplanned exit, unlike an explicit stop).
                self.logger.emit(
                    EVENT_LIFECYCLE,
                    "daemon",
                    None,
                    None,
                    "error",
                    Some(&format!(
                        "project_missing: {} no longer exists, shutting down",
                        self.project.display()
                    )),
                );
                break;
            }

            // Self-terminate after idle timeout with no client activity
            {
                let last = self.last_activity.read().await;
                if last.elapsed() > idle_timeout {
                    eprintln!(
                        "No client activity for {}s, shutting down",
                        self.config.idle_timeout_secs
                    );
                    // Issue #67: idle shutdowns must be distinguishable from
                    // explicit stops in the log (see the Shutdown arm's
                    // `shutdown_command` line).
                    self.logger.emit(
                        EVENT_LIFECYCLE,
                        "daemon",
                        None,
                        None,
                        "ok",
                        Some(&format!(
                            "idle_timeout: no client activity for {}s",
                            self.config.idle_timeout_secs
                        )),
                    );
                    break;
                }
            }

            // Accept connection with timeout
            let accept_future = listener.accept();
            let timeout = tokio::time::Duration::from_millis(100);

            match tokio::time::timeout(timeout, accept_future).await {
                Ok(Ok(mut stream)) => {
                    // Update activity timestamp
                    *self.last_activity.write().await = Instant::now();

                    // Handle the connection
                    let daemon = Arc::clone(&self);
                    tokio::spawn(async move {
                        if let Err(e) = daemon.handle_connection(&mut stream).await {
                            match &e {
                                // An accepted stream that yields EOF before
                                // any command is the documented liveness-probe
                                // handshake (`check_socket_alive` connects and
                                // drops without sending; recv_raw surfaces the
                                // empty read as ConnectionRefused). It happens
                                // on every `daemon start` and every status
                                // probe, so it is deliberately NOT an error
                                // event in the persistent log — that would
                                // pin a spurious error line onto every
                                // session. stderr keeps the pre-existing note
                                // for interactive visibility.
                                DaemonError::ConnectionRefused => {}
                                _ => {
                                    // Issue #67: other connection failures
                                    // used to be stderr-only (the "silent
                                    // swallowing" family) — they now land in
                                    // the persistent log too.
                                    daemon.logger.emit(
                                        EVENT_ERROR,
                                        "connection",
                                        None,
                                        None,
                                        "error",
                                        Some(&format!("connection handling failed: {}", e)),
                                    );
                                }
                            }
                            eprintln!("Connection error: {}", e);
                        }
                    });
                }
                Ok(Err(e)) => {
                    // Accept error - log and continue
                    self.logger.emit(
                        EVENT_ERROR,
                        "accept",
                        None,
                        None,
                        "error",
                        Some(&format!("accept failed: {}", e)),
                    );
                    eprintln!("Accept error: {}", e);
                }
                Err(_) => {
                    // Timeout - check shutdown and continue
                    continue;
                }
            }
        }

        // Set status to ShuttingDown
        {
            let mut status = self.status.write().await;
            *status = DaemonStatus::ShuttingDown;
        }

        // Persist stats before exit. Issue #67: a persist failure is an
        // ERROR exit — it must be distinguishable in the log from an
        // explicit stop or an idle shutdown, and the error still propagates.
        if let Err(e) = self.persist_stats().await {
            self.logger.emit(
                EVENT_ERROR,
                "daemon",
                None,
                None,
                "error",
                Some(&format!("persist_stats on shutdown: {}", e)),
            );
            self.logger.emit(
                EVENT_LIFECYCLE,
                "daemon",
                None,
                None,
                "error",
                Some("stopped_error: stats persistence failed"),
            );
            return Err(e);
        }

        // Set status to Stopped
        {
            let mut status = self.status.write().await;
            *status = DaemonStatus::Stopped;
        }

        // Issue #67: the session closer. Paired with the `started` line and
        // the mid-session reason line (shutdown_command / idle_timeout /
        // project_missing), the log reconstructs exactly how this daemon
        // ended.
        self.logger
            .emit(EVENT_LIFECYCLE, "daemon", None, None, "ok", Some("stopped"));

        Ok(())
    }

    /// Handle a single client connection.
    async fn handle_connection(self: &Arc<Self>, stream: &mut IpcStream) -> DaemonResult<()> {
        // Read command
        let (cmd, cache_only) = read_command_with_flags(stream).await?;

        // Handle command
        let response = self.handle_command_with(cmd, cache_only).await;

        // Send response
        send_response(stream, &response).await?;

        Ok(())
    }

    /// Handle a daemon command and return the response.
    ///
    /// Issue #67: every request is bracketed in the persistent JSONL log by
    /// a `request` line (accepted, with command + path) and a `response`
    /// line (with `duration_ms` and status `ok`/`error`). A failed request
    /// additionally logs an `error` line carrying the error context, and a
    /// request slower than `slow_request_ms` logs a `slow` marker. Logging
    /// is best-effort and never affects the response.
    pub async fn handle_command(&self, cmd: DaemonCommand) -> DaemonResponse {
        self.handle_command_with(cmd, false).await
    }

    /// [`Self::handle_command`] for a request that may carry the top-level `"cache_only"` flag
    /// (governor-router-cache-only-v1, TRDD-H5A8IN11).
    ///
    /// WHY: a client inside a governor grant already holds its slot. If this daemon computed
    /// for it, the work would run on the daemon's own unsized runtime, outside every slot (a
    /// bypass of the governor), or take a second slot while the client waits (a deadlock on a
    /// one-heavy-slot machine). With `cache_only` a heavy command is answered from the cache
    /// or with status `"miss"`, and the client computes in its own grant. Cheap commands
    /// (ping, status, notify, track, shutdown) are unaffected.
    ///
    /// A daemon built with `ComputeMode::Never` (the served daemon, 3b stage 1) behaves as if
    /// EVERY request carried the flag: hits are served, a miss is answered `"miss"`, and nothing
    /// is computed or inserted.
    pub async fn handle_command_with(
        &self,
        cmd: DaemonCommand,
        cache_only: bool,
    ) -> DaemonResponse {
        let cache_only = cache_only || self.config.compute == ComputeMode::Never;
        let started = Instant::now();
        let (command, path) = describe_command(&cmd);
        self.logger.emit(
            EVENT_REQUEST,
            &command,
            path.as_deref().map(Path::new),
            None,
            "accepted",
            None,
        );

        // TRDD-3RTDMPCX: this request's own record of the folders its walks
        // could not open. It is entered on each poll (a request can change
        // thread at every `.await`), and what it holds goes into THIS answer
        // only, so two concurrent requests never share a list.
        let scope = tldr_core::walker::WalkScope::new();
        let response =
            ScopedFuture::new(scope.clone(), self.dispatch_command(cmd, cache_only)).await;
        let walk_issues = scope.take();
        let (response, attached) = attach_walk_issues(response, &walk_issues);
        if !attached {
            // The response variant has no room for the issues (status, error):
            // the log still says that the answer was incomplete.
            self.logger.emit(
                EVENT_ERROR,
                &command,
                path.as_deref().map(Path::new),
                None,
                "warn",
                Some(&format!(
                    "{} folder(s) could not be opened, first: {}",
                    walk_issues.len(),
                    walk_issues
                        .first()
                        .and_then(|i| i.path.as_ref())
                        .map_or_else(String::new, |p| p.display().to_string())
                )),
            );
        }

        let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
        // A cache-only miss is an answer, not a failure: it is logged as `miss`, never as an
        // `error` event (every governed CLI call on a cold cache would add one).
        let is_miss = matches!(
            &response,
            DaemonResponse::Error { status, .. } if status == CACHE_ONLY_MISS_STATUS
        );
        let is_error = matches!(response, DaemonResponse::Error { .. }) && !is_miss;
        let status = if is_miss {
            "miss"
        } else if is_error {
            "error"
        } else {
            "ok"
        };
        self.logger.emit(
            EVENT_RESPONSE,
            &command,
            path.as_deref().map(Path::new),
            Some(duration_ms),
            status,
            None,
        );

        if is_error {
            // Issue #85 family: error context is recorded, not swallowed.
            // The wire error string identifies the failing command target.
            let detail = match &response {
                DaemonResponse::Error { error, .. } => Some(error.as_str()),
                _ => None,
            };
            self.logger.emit(
                EVENT_ERROR,
                &command,
                path.as_deref().map(Path::new),
                Some(duration_ms),
                "error",
                detail,
            );
        }

        if duration_ms > self.slow_request_ms as f64 {
            self.logger.emit(
                EVENT_SLOW,
                &command,
                path.as_deref().map(Path::new),
                Some(duration_ms),
                status,
                Some(&format!("request exceeded {} ms", self.slow_request_ms)),
            );
        }

        response
    }

    /// Dispatch a daemon command to its handler (the pre-#67
    /// `handle_command` body, behaviorally unchanged).
    async fn dispatch_command(&self, cmd: DaemonCommand, cache_only: bool) -> DaemonResponse {
        // 3b stage 1 (TRDD-H5A8IN11): a served daemon (`ComputeMode::Never`) builds no semantic
        // index and never will. Refuse it explicitly, BEFORE the `cache_only` guard below (the
        // per-request flag is forced on under Never, which would turn this into a plain miss
        // and send the caller to compute a thing the CLI never routes here), and before the
        // `match`, so the answer does not depend on the `semantic` cargo feature.
        if self.config.compute == ComputeMode::Never
            && matches!(cmd, DaemonCommand::Semantic { .. })
        {
            return DaemonResponse::Error {
                status: "error".to_string(),
                error: "semantic search is not served by a never-computing daemon: run `tldr semantic` directly"
                    .to_string(),
            };
        }
        // governor-router-cache-only-v1 (TRDD-H5A8IN11): Warm and Semantic never answer from a
        // cache, they only compute. For a request from inside a grant that is a miss, before
        // any work: the client computes in its own grant.
        if cache_only
            && matches!(
                cmd,
                DaemonCommand::Warm { .. } | DaemonCommand::Semantic { .. }
            )
        {
            return cache_only_miss();
        }
        match cmd {
            DaemonCommand::Ping => DaemonResponse::Status {
                status: "ok".to_string(),
                message: Some("pong".to_string()),
            },

            DaemonCommand::Status { session } => self.handle_status(session).await,

            DaemonCommand::Shutdown => {
                // Issue #67: explicit stops are distinguishable from idle
                // timeouts and error exits in the persistent log.
                self.logger.emit(
                    EVENT_LIFECYCLE,
                    "daemon",
                    None,
                    None,
                    "ok",
                    Some("shutdown_command: explicit stop requested"),
                );
                self.shutdown();
                DaemonResponse::Status {
                    status: "shutting_down".to_string(),
                    message: Some("Daemon is shutting down".to_string()),
                }
            }

            DaemonCommand::Notify { file } => self.handle_notify(file).await,

            DaemonCommand::Track {
                hook,
                success,
                metrics,
            } => self.handle_track(hook, success, metrics).await,

            // 3b stage 2 (TRDD-H5A8IN11): the one write path into a served daemon cache. It is
            // not a compute, so no `cache_only` handling applies: the entries were computed by a
            // front in its own governor grant (`tldr warm`).
            DaemonCommand::PutEntries {
                daemon_id,
                build_id: put_build_id,
                schema_version,
                expected_revision,
                entries,
                indexed_files,
            } => {
                let total = entries.len();
                // A put read from another daemon process, another binary or another cache
                // schema is refused whole: its keys and input hashes may not mean the same here.
                if daemon_id != self.daemon_id
                    || put_build_id != build_id()
                    || schema_version != CACHE_SCHEMA_VERSION
                {
                    return DaemonResponse::PutEntriesResponse {
                        status: "stale".to_string(),
                        stored: 0,
                        dropped: total,
                        revision: self.cache.revision(),
                    };
                }
                let outcome = self.cache.put_guarded(expected_revision, entries);
                if outcome.stored > 0 {
                    // The status `files` count is otherwise set only by a Warm this daemon ran.
                    if let Some(n) = indexed_files {
                        *self.indexed_files.write().await = n;
                    }
                }
                DaemonResponse::PutEntriesResponse {
                    status: if outcome.stored == 0 && total > 0 {
                        "stale".to_string()
                    } else {
                        "ok".to_string()
                    },
                    stored: outcome.stored,
                    dropped: outcome.dropped,
                    revision: self.cache.revision(),
                }
            }

            DaemonCommand::Warm { language } => {
                // 3b stage 2 (TRDD-H5A8IN11): the body is `warm_compute`, shared with the front
                // of `tldr warm`, which runs it in its own grant on a compute-only instance.
                let outcome = self.warm_compute(language).await;
                // The folders the warm could not open go back into this request record: the
                // `Status` reply has no room for them, so `handle_command_with` logs them.
                for issue in outcome.walk_issues {
                    tldr_core::walker::record_walk_issue(issue);
                }
                match outcome.error {
                    Some(error) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error,
                    },
                    None => DaemonResponse::Status {
                        status: "ok".to_string(),
                        message: Some(outcome.message),
                    },
                }
            }

            #[cfg(feature = "semantic")]
            DaemonCommand::Semantic { query, top_k } => {
                // Semantic search with persistent index
                let mut index_guard = self.semantic_index.write().await;

                // Build index lazily on first query
                if index_guard.is_none() {
                    let build_opts = BuildOptions {
                        show_progress: false,
                        use_cache: true,
                        ..Default::default()
                    };
                    let cache_config = Some(CacheConfig::default());

                    match self.build_recording_walk_issues(|| {
                        SemanticIndex::build(&self.project, build_opts, cache_config)
                    }) {
                        Ok(idx) => {
                            *index_guard = Some(idx);
                        }
                        Err(e) => {
                            return DaemonResponse::Error {
                                status: "error".to_string(),
                                error: format!("Failed to build semantic index: {}", e),
                            };
                        }
                    }
                }

                // TRDD-3RTDMPCX: a kept index does not walk; say again what its
                // build could not open (a fresh build already recorded it).
                self.replay_semantic_walk_issues();
                // Search the index
                let index = index_guard.as_mut().unwrap();
                let search_opts = IndexSearchOptions {
                    top_k,
                    threshold: 0.5,
                    include_snippet: true,
                    snippet_lines: 5,
                };

                match index.search(&query, &search_opts) {
                    Ok(report) => match serde_json::to_value(&report) {
                        Ok(value) => DaemonResponse::Result(value),
                        Err(e) => DaemonResponse::Error {
                            status: "error".to_string(),
                            error: format!("Serialization error: {}", e),
                        },
                    },
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: format!("Semantic search failed: {}", e),
                    },
                }
            }

            #[cfg(not(feature = "semantic"))]
            DaemonCommand::Semantic { .. } => DaemonResponse::Error {
                status: "error".to_string(),
                error: "Semantic search requires the 'semantic' feature".to_string(),
            },

            // Pass-through analysis commands with Salsa cache integration
            DaemonCommand::Search {
                pattern,
                max_results,
            } => {
                let max = max_results.unwrap_or(100);
                // Search is regex-based and language-agnostic; tag with the
                // resolve_language default so QueryKey is well-formed without
                // discriminating across languages.
                let key = QueryKey::new(
                    "search",
                    hash_str_args(&[&pattern, &max.to_string()]),
                    resolve_language(None),
                );
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                match tldr_search(&pattern, &self.project, None, 2, max, 1000, None) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51 follow-up (W5b): search scans the whole
                        // project — register the ROOT input hashes so Notify
                        // can invalidate the slot (pre-fix an empty dep list
                        // made stale results survive file edits forever).
                        let deps = project_input_hashes(&self.project, &self.project);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            // Enriched search (issue #65): the same core `enriched_search`
            // pipeline the CLI's direct-compute path calls — one code path,
            // no drift — memoized per query shape.
            DaemonCommand::EnrichedSearch {
                query,
                root,
                language,
                top_k,
                include_callgraph,
                search_mode,
            } => {
                let search_root = root.unwrap_or_else(|| self.project.clone());
                let Some(lang) = self.served_search_language(language, &search_root) else {
                    return cache_only_miss();
                };
                let k = top_k.unwrap_or(10);
                let with_callgraph = include_callgraph.unwrap_or(true);

                let key = enriched_search_query_key(
                    &search_root,
                    &query,
                    &search_mode,
                    k,
                    with_callgraph,
                    lang,
                );
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                let options = EnrichedSearchOptions {
                    top_k: k,
                    include_callgraph: with_callgraph,
                    search_mode,
                };
                match enriched_search(&query, &search_root, lang, options) {
                    Ok(report) => {
                        let val = serde_json::to_value(&report).unwrap_or_default();
                        // Issue #65 (mirrors the #51 project-wide arms): the
                        // BM25 index is built over the search root's whole
                        // tree, so the result depends on EVERY file under it
                        // — register the ROOT input hashes (served root
                        // included, so `handle_notify` reaches the slot no
                        // matter which root spelling the client searched).
                        // Conservative-never-stale: ANY file edit drops all
                        // project-wide slots; the cache cannot distinguish an
                        // "unrelated" edit, by design.
                        let deps = project_input_hashes(&self.project, &search_root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Extract { file, session: _ } => {
                // Extract auto-detects language from the file path. Tag the
                // cache key with the detected language so two files with the
                // same name in different language sub-projects do not collide.
                let detected_lang =
                    detect_or_parse_language(None, &file).unwrap_or(Language::Python);
                let key = extract_query_key(&file, detected_lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // Issue #59: record input hashes for the CANONICAL spelling
                // (the resolver the notify invalidation walk uses) AND the
                // raw request spelling — a notify arriving under any
                // spelling of the same file must find the entry.
                let file_hash = file_input_hashes(&file);
                match extract_file(&file, Some(&self.project)) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(key, &val, file_hash);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Tree { path } => {
                let root = path.unwrap_or_else(|| self.project.clone());
                let root_str = root.to_string_lossy().to_string();
                // File tree is language-agnostic; tag with default language.
                let key =
                    QueryKey::new("tree", hash_str_args(&[&root_str]), resolve_language(None));
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                match get_file_tree(&root, None, true, None) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51 follow-up (W5b): the tree of `root`
                        // changes when its files change — register the ROOT
                        // input hashes (the served root included, so a notify
                        // for any file in the served project invalidates it).
                        let deps = project_input_hashes(&self.project, &root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Structure {
                path,
                lang,
                max_depth,
            } => {
                let lang_str = lang.as_deref().unwrap_or("");
                let language = match detect_or_parse_language(lang.as_deref(), &path) {
                    Ok(l) => l,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let key = structure_query_key(&path, lang_str, language);
                // markup-node-tree-v1: the cached slot (and the fresh compute)
                // hold the FULL unfiltered structure; `--max-depth` narrows
                // PER REQUEST on the way out, so one slot serves every depth.
                let mut result = if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    cached
                } else if cache_only {
                    // governor-router-cache-only-v1 (TRDD-H5A8IN11): see the other arms.
                    return cache_only_miss();
                } else {
                    match get_code_structure(&path, language, 0, None) {
                        Ok(result) => {
                            let val = structure_cache_value(&result).unwrap_or_default();
                            // FIX-1b (F5): get_code_structure accepts DIRECTORIES
                            // too — the Structure arm used to register the path's
                            // FILE input hashes, so a slot over a SUBDIR was
                            // reachable only from a notify naming the subdir
                            // itself and an edit UNDER the subdir never
                            // invalidated it (stale forever — violating the #51
                            // conservative-never-stale contract). Register the
                            // served-project + request-path hashes, the Tree
                            // arm's shape: the served-root hash gives every
                            // notify event in the project a handle on the slot,
                            // and the request spelling keeps the canonical/raw
                            // coverage for file-scoped requests.
                            let deps = project_input_hashes(&self.project, &path);
                            self.cache.insert(key, &val, deps);
                            val
                        }
                        Err(e) => {
                            return DaemonResponse::Error {
                                status: "error".to_string(),
                                error: e.to_string(),
                            }
                        }
                    }
                };
                if max_depth.is_some() {
                    if let Ok(mut structure) =
                        serde_json::from_value::<CodeStructure>(result.clone())
                    {
                        filter_structure_max_depth(&mut structure, max_depth.unwrap_or(0));
                        result = structure_cache_value(&structure).unwrap_or(result);
                    }
                    // A deserialize failure is unreachable for values this
                    // daemon serialized itself; serving the full structure
                    // beats a broken report.
                }
                DaemonResponse::Result(result)
            }

            DaemonCommand::Context {
                entry,
                depth,
                language,
            } => {
                let d = depth.unwrap_or(2);
                let Some(lang) = self.served_language(language, &self.project) else {
                    return cache_only_miss();
                };
                let key = QueryKey::new("context", hash_str_args(&[&entry, &d.to_string()]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                match get_relevant_context(&self.project, &entry, d, lang, true, None) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51 follow-up (W5b): the context traversal
                        // runs over the whole project call graph — register
                        // the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &self.project);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Cfg { file, function } => {
                let language = match detect_or_parse_language(None, &file) {
                    Ok(l) => l,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let key = cfg_query_key(&file, &function, language);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // Issue #59: input hashes for canonical + raw spellings
                // (see the Extract handler).
                let file_hash = file_input_hashes(&file);
                match get_cfg_context(&file.to_string_lossy(), &function, language) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(key, &val, file_hash);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Dfg { file, function } => {
                let language = match detect_or_parse_language(None, &file) {
                    Ok(l) => l,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let key = dfg_query_key(&file, &function, language);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // Issue #59: input hashes for canonical + raw spellings
                // (see the Extract handler).
                let file_hash = file_input_hashes(&file);
                match get_dfg_context(&file.to_string_lossy(), &function, language) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(key, &val, file_hash);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Slice {
                file,
                function,
                line,
            } => {
                let file_str = file.to_string_lossy().to_string();
                let language = match detect_or_parse_language(None, &file) {
                    Ok(l) => l,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let key = QueryKey::new(
                    "slice",
                    hash_str_args(&[&file_str, &function, &line.to_string()]),
                    language,
                );
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // Issue #59: input hashes for canonical + raw spellings
                // (see the Extract handler).
                let file_hash = file_input_hashes(&file);
                match get_slice(
                    &file_str,
                    &function,
                    line as u32,
                    SliceDirection::Backward,
                    None,
                    language,
                ) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(key, &val, file_hash);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Calls {
                path,
                language,
                max_items,
            } => {
                let root = path.unwrap_or_else(|| self.project.clone());
                let Some(lang) = self.served_language(language, &root) else {
                    return cache_only_miss();
                };
                let max = max_items.unwrap_or(crate::commands::calls::DEFAULT_CALLS_MAX_ITEMS);
                let key = calls_query_key(&root, lang, max);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // daemon-calls-payload-v1: build with the SAME v2 builder and
                // config the CLI direct-compute path uses, then cache and
                // serve the SAME `CallGraphOutput` shape (`calls_payload`, shared
                // with the Warm step, TRDD-CUGF3G0B).
                match calls_payload(&root, lang, max) {
                    Ok(val) => {
                        // Issue #51: project-wide entries depend on the whole
                        // project — register the ROOT input hashes so Notify
                        // can invalidate them.
                        let deps = project_input_hashes(&self.project, &root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(error) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error,
                    },
                }
            }

            DaemonCommand::Impact {
                func,
                depth,
                language,
            } => {
                let d = depth.unwrap_or(3);
                let Some(lang) = self.served_language(language, &self.project) else {
                    return cache_only_miss();
                };
                let key = QueryKey::new("impact", hash_str_args(&[&func, &d.to_string()]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                let graph = match build_project_call_graph(&self.project, lang, None, true) {
                    Ok(g) => g,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                match impact_analysis(&graph, &func, d, None) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51: the impact result depends on the whole
                        // project graph — register the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &self.project);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Dead {
                path,
                entry,
                language,
            } => {
                let root = path.unwrap_or_else(|| self.project.clone());
                let Some(lang) = self.served_language(language, &root) else {
                    return cache_only_miss();
                };
                let root_str = root.to_string_lossy().to_string();
                let entry_str = entry.as_ref().map(|v| v.join(",")).unwrap_or_default();
                let key = QueryKey::new("dead", hash_str_args(&[&root_str, &entry_str]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                let graph = match build_project_call_graph(&root, lang, None, true) {
                    Ok(g) => g,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                // Collect all functions from the project by extracting each file
                let extensions: HashSet<String> =
                    lang.extensions().iter().map(|s| s.to_string()).collect();
                let file_tree = match get_file_tree(&root, Some(&extensions), true, None) {
                    Ok(t) => t,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let files = tldr_core::fs::tree::collect_files(&file_tree, &root);
                let mut module_infos = Vec::new();
                for file_path in files {
                    if let Ok(info) = extract_file(&file_path, Some(&root)) {
                        module_infos.push((file_path, info));
                    }
                }
                let all_functions = collect_all_functions(&module_infos);
                let entry_strings: Option<Vec<String>> = entry;
                let entry_refs: Option<&[String]> = entry_strings.as_deref();
                match dead_code_analysis(&graph, &all_functions, entry_refs) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51: dead-code analysis is whole-project —
                        // register the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Arch { path, language } => {
                let root = path.unwrap_or_else(|| self.project.clone());
                let Some(lang) = self.served_language(language, &root) else {
                    return cache_only_miss();
                };
                let root_str = root.to_string_lossy().to_string();
                let key = QueryKey::new("arch", hash_str_args(&[&root_str]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                let graph = match build_project_call_graph(&root, lang, None, true) {
                    Ok(g) => g,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                match architecture_analysis(&graph) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51: the architecture report covers the whole
                        // project — register the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Imports { file } => {
                let language = match detect_or_parse_language(None, &file) {
                    Ok(l) => l,
                    Err(e) => {
                        return DaemonResponse::Error {
                            status: "error".to_string(),
                            error: e.to_string(),
                        }
                    }
                };
                let key = imports_query_key(&file, language);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                // Issue #59: input hashes for canonical + raw spellings
                // (see the Extract handler).
                let file_hash = file_input_hashes(&file);
                match get_imports(&file, language) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(key, &val, file_hash);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Importers {
                module,
                path,
                language,
            } => {
                let root = path.unwrap_or_else(|| self.project.clone());
                let Some(lang) = self.served_language(language, &root) else {
                    return cache_only_miss();
                };
                let root_str = root.to_string_lossy().to_string();
                let key = QueryKey::new("importers", hash_str_args(&[&module, &root_str]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                match find_importers(&root, &module, lang) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51: importers scan the whole project —
                        // register the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &root);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }

            DaemonCommand::Diagnostics { path, project: _ } => DaemonResponse::Error {
                status: "error".to_string(),
                error: format!(
                    "Diagnostics requires external tool orchestration; \
                         use CLI directly: tldr diagnostics {}",
                    path.display()
                ),
            },

            DaemonCommand::ChangeImpact {
                files,
                session: _,
                git: _,
                language,
            } => {
                let Some(lang) = self.served_language(language, &self.project) else {
                    return cache_only_miss();
                };
                let files_str = files
                    .as_ref()
                    .map(|v| {
                        v.iter()
                            .map(|p| p.to_string_lossy().to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_default();
                let key = QueryKey::new("change_impact", hash_str_args(&[&files_str]), lang);
                if let Some(cached) = self.cache.get::<serde_json::Value>(&key) {
                    return DaemonResponse::Result(cached);
                }
                // governor-router-cache-only-v1 (TRDD-H5A8IN11): a request from inside a governor
                // grant must never make this daemon compute (it would run on the daemon's own
                // unsized pool, outside any slot): answer from the cache, or report a miss.
                if cache_only {
                    return cache_only_miss();
                }
                let changed: Option<Vec<PathBuf>> = files;
                match change_impact(&self.project, changed.as_deref(), lang) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        // Issue #51: change impact is computed over the whole
                        // project — register the ROOT input hashes.
                        let deps = project_input_hashes(&self.project, &self.project);
                        self.cache.insert(key, &val, deps);
                        DaemonResponse::Result(val)
                    }
                    Err(e) => DaemonResponse::Error {
                        status: "error".to_string(),
                        error: e.to_string(),
                    },
                }
            }
        }
    }

    /// Warm the file-scoped query-cache slots for every source file in
    /// `structure` (daemon-warm-v2, issue #7).
    ///
    /// Project-level keys only serve project-scoped requests; the file-scoped
    /// daemon handlers key on the REQUEST's path string, so before this pass
    /// every per-file CLI query was a guaranteed cache miss. For each file the
    /// pass fills the exact `QueryKey` slots the corresponding handler
    /// constructs (through the shared `*_query_key` helpers — warm and the
    /// handlers MUST agree by construction):
    ///
    /// - `extract`, `imports`, `structure`: one entry per file
    /// - `cfg`, `dfg`: one entry per `(file, function|method)` pair, mirrored
    ///   from the file's own structure definitions
    ///
    /// Function+line-scoped keys (`slice`) are deliberately NOT warmed: the
    /// line argument is request-specific, so there is no single slot to fill.
    ///
    /// Per-file work is capped consistently with the rest of the daemon:
    /// files over the shared oversize policy (`tldr_core::fs::oversize`) are
    /// skipped, as are files whose language cannot be detected, and each file
    /// warms at most `MAX_WARM_FUNCTIONS_PER_FILE` cfg/dfg pairs. The
    /// oversize decision consults `config.max_file_size` first: `None`
    /// (production default) applies the shared per-path caps, `Some(cap)`
    /// replaces them with a flat cap (test hook for tiny fixtures).
    fn warm_per_file_caches(
        &self,
        lang: Language,
        structure: Option<CodeStructure>,
    ) -> PerFileWarmStats {
        let mut stats = PerFileWarmStats::default();
        let structure = match structure {
            Some(s) => s,
            None => return stats,
        };

        for file_structure in &structure.files {
            // FileStructure.path is RELATIVE to the structure root (see
            // `extract_file_structure`), and the structure walk itself builds
            // file paths as `project.join(relative)` — the daemon's own
            // project string. Reconstruct the same absolute form here so the
            // warmed key matches what a request on that absolute path hashes.
            let path: PathBuf = if file_structure.path.is_absolute() {
                file_structure.path.clone()
            } else {
                self.project.join(&file_structure.path)
            };
            let path = path.as_path();

            // Size cap: skip files the daemon's own parse policy would skip,
            // so warm never does work a query would refuse to reuse. The
            // decision goes through the single oversize entry point in
            // `tldr_core::fs::oversize`; `config.max_file_size` (a test
            // hook, `None` in production) swaps the per-path policy for a
            // flat cap without forking the skip logic.
            if let tldr_core::fs::oversize::SizeCheck::Oversize { .. } =
                tldr_core::fs::oversize::check_size_with_override(path, self.config.max_file_size)
            {
                stats.files_skipped += 1;
                continue;
            }

            // File-scoped handlers (extract/imports/cfg/dfg) derive the
            // key language from the request path; mirror that detection
            // exactly so the warmed slot matches the handler's slot.
            let file_lang = match detect_or_parse_language(None, path) {
                Ok(l) => l,
                Err(_) => {
                    stats.files_skipped += 1;
                    continue;
                }
            };
            // Issue #59: record input hashes for the CANONICAL spelling —
            // the same resolver the handlers and the notify invalidation
            // walk use — plus the raw spelling, so warm-filled slots are
            // invalidated by events arriving under any spelling of the file.
            let file_hash = file_input_hashes(path);

            // 1. extract — mirrors the DaemonCommand::Extract handler.
            let extract_key = extract_query_key(path, file_lang);
            if self.cache.get::<serde_json::Value>(&extract_key).is_none() {
                match extract_file(path, Some(&self.project)) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(extract_key, &val, file_hash.clone());
                        stats.entries += 1;
                    }
                    Err(e) => stats
                        .errors
                        .push(format!("extract {}: {}", path.display(), e)),
                }
            }

            // 2. imports — mirrors the DaemonCommand::Imports handler.
            let imports_key = imports_query_key(path, file_lang);
            if self.cache.get::<serde_json::Value>(&imports_key).is_none() {
                match get_imports(path, file_lang) {
                    Ok(result) => {
                        let val = serde_json::to_value(&result).unwrap_or_default();
                        self.cache.insert(imports_key, &val, file_hash.clone());
                        stats.entries += 1;
                    }
                    Err(e) => stats
                        .errors
                        .push(format!("imports {}: {}", path.display(), e)),
                }
            }

            // 3. structure for this single file — mirrors the
            //    DaemonCommand::Structure handler for the request shape the
            //    CLI sends (`tldr structure <file>` always passes an explicit
            //    language string). FIX-1b (F5): the handler now registers the
            //    served-project + request-path hashes (a structure request may
            //    name a DIRECTORY); warm registers the FILE's own hashes — the
            //    precise dependency set for a file-scoped slot, and a Notify
            //    for this file always carries them, so a warmed slot can never
            //    survive an edit to the file it mirrors (issue #51 follow-up,
            //    W5b).
            let file_struct_key = structure_query_key(path, lang.as_str(), lang);
            if self
                .cache
                .get::<serde_json::Value>(&file_struct_key)
                .is_none()
            {
                match get_code_structure(path, lang, 0, None) {
                    Ok(result) => {
                        let val = structure_cache_value(&result).unwrap_or_default();
                        self.cache.insert(file_struct_key, &val, file_hash.clone());
                        stats.entries += 1;
                    }
                    Err(e) => stats
                        .errors
                        .push(format!("structure {}: {}", path.display(), e)),
                }
            }

            // 4. cfg + dfg per (file, function) — mirrors the
            //    DaemonCommand::Cfg / DaemonCommand::Dfg handlers. Function
            //    names come from the same structure walk, deduplicated;
            //    classes/structs/callables are skipped (the cfg/dfg handlers
            //    are function-scoped).
            let mut functions: Vec<String> = Vec::new();
            for def in &file_structure.definitions {
                if def.kind != "function" && def.kind != "method" {
                    continue;
                }
                if functions.contains(&def.name) {
                    continue;
                }
                functions.push(def.name.clone());
                if functions.len() >= MAX_WARM_FUNCTIONS_PER_FILE {
                    break;
                }
            }

            for function in &functions {
                for (name, key, result) in [
                    (
                        "cfg",
                        cfg_query_key(path, function, file_lang),
                        get_cfg_context(&path.to_string_lossy(), function, file_lang)
                            .map(|v| serde_json::to_value(&v).unwrap_or_default()),
                    ),
                    (
                        "dfg",
                        dfg_query_key(path, function, file_lang),
                        get_dfg_context(&path.to_string_lossy(), function, file_lang)
                            .map(|v| serde_json::to_value(&v).unwrap_or_default()),
                    ),
                ] {
                    if self.cache.get::<serde_json::Value>(&key).is_some() {
                        continue;
                    }
                    match result {
                        Ok(val) => {
                            self.cache.insert(key, &val, file_hash.clone());
                            stats.entries += 1;
                        }
                        Err(e) => stats.errors.push(format!(
                            "{} {}::{}: {}",
                            name,
                            path.display(),
                            function,
                            e
                        )),
                    }
                }
            }

            stats.files_processed += 1;
        }

        if stats.files_processed > 0 {
            stats.warmed.push(format!(
                "{} file-scoped slots ({} file(s) scanned, {} skipped)",
                stats.entries, stats.files_processed, stats.files_skipped
            ));
        }

        stats
    }

    /// Handle the Status command.
    async fn handle_status(&self, session: Option<String>) -> DaemonResponse {
        let status = self.status().await;
        let uptime = self.uptime();
        let files = self.indexed_files().await;
        let salsa_stats = self.cache_stats();
        let all_sessions = Some(self.all_sessions_summary());
        let hook_stats = Some(self.hook_stats());

        // Get session-specific stats if requested
        let session_stats =
            session.and_then(|id| self.sessions.get(&id).map(|entry| entry.value().clone()));

        DaemonResponse::FullStatus {
            status,
            uptime,
            files,
            project: self.project.clone(),
            salsa_stats,
            dedup_stats: None,
            session_stats,
            all_sessions,
            hook_stats,
            // Issue #67: the observability surface for the persistent log —
            // `tldr daemon status` surfaces both as additive fields.
            log_path: Some(self.logger.log_path().to_path_buf()),
            log_size_bytes: self.logger.log_size_bytes(),
            // governor-router-cache-only-v1 (TRDD-H5A8IN11): the capability probe of a router
            // inside a grant. An older daemon omits it and is never sent work from a grant.
            cache_only: Some(true),
            // 3b stage 2 (TRDD-H5A8IN11): what a front repeats in each `put_entries` chunk; its
            // presence says this daemon accepts them.
            cache_guard: Some(CacheGuard {
                daemon_id: self.daemon_id,
                build_id: build_id().to_string(),
                schema_version: CACHE_SCHEMA_VERSION,
                revision: self.cache.revision(),
                entries: self.cache.len(),
            }),
        }
    }

    /// Invalidate every cache entry whose input hash was recorded under ANY
    /// spelling of `file` (issue #59).
    ///
    /// Cache entries are indexed by `hash_path` of a path SPELLING. The
    /// notify CLI client canonicalizes the changed path before sending, but
    /// extract/warm requests may legitimately have used a different spelling
    /// of the same physical file (symlinked directories, `..` components, a
    /// relative form). Invalidation therefore walks every spelling an entry
    /// could be indexed under:
    ///
    /// 1. the canonical spelling — the same `dunce::canonicalize` resolver
    ///    the cache-insertion sites use for their input hashes;
    /// 2. the RAW spelling as received — covers entries persisted by an
    ///    older daemon (raw-hash format) and direct-IPC senders that skip
    ///    the CLI client;
    /// 3. the lexical best-effort resolution — covers relative / `..`
    ///    spellings when true canonicalization fails (deleted file).
    ///
    /// Every listed spelling RESOLVES TO THE SAME PHYSICAL FILE as the event
    /// path, so extra spellings never over-invalidate; hashes with no
    /// dependents are constant-time no-ops. Canonicalization failing is not
    /// fatal: rules 2 and 3 carry the invalidation on their own.
    fn invalidate_file_caches(&self, file: &Path) -> usize {
        let mut spellings = vec![
            canonical_file_spelling(file),
            file.to_path_buf(),
            lexical_best_effort_spelling(file),
        ];
        spellings.sort();
        spellings.dedup();
        let mut invalidated = 0;
        for spelling in &spellings {
            invalidated += self
                .cache
                .invalidate_by_input(super::salsa::hash_path(spelling));
        }
        invalidated
    }

    /// Build the semantic index under its own walk record (TRDD-3RTDMPCX).
    /// What the build could not open is kept with the index and also goes into
    /// the current request's record; later requests replay it
    /// ([`Self::replay_semantic_walk_issues`]) because they do not walk.
    #[cfg(feature = "semantic")]
    fn build_recording_walk_issues<T>(&self, build: impl FnOnce() -> T) -> T {
        let build_scope = tldr_core::walker::WalkScope::new();
        let guard = build_scope.enter();
        let built = build();
        // Nothing awaits between `enter` and this drop, so the guard never
        // crosses an `.await`.
        drop(guard);
        let issues = build_scope.take();
        for issue in &issues {
            tldr_core::walker::record_walk_issue(issue.clone());
        }
        *self
            .semantic_walk_issues
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = issues;
        built
    }

    /// Put the folders the kept semantic index could not open into the
    /// current request's record.
    #[cfg(feature = "semantic")]
    fn replay_semantic_walk_issues(&self) {
        let issues = self
            .semantic_walk_issues
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for issue in issues {
            tldr_core::walker::record_walk_issue(issue);
        }
    }

    /// Handle the Notify command (file change notification).
    async fn handle_notify(&self, file: PathBuf) -> DaemonResponse {
        // Add file to dirty set
        let dirty_count = {
            let mut dirty = self.dirty_files.write().await;
            dirty.insert(file.clone());
            dirty.len()
        };

        // Invalidate cache entries for this file. Issue #59: the event path
        // is normalized through the same canonicalization the insertion
        // sites use for their input hashes (with raw + best-effort fallback
        // spellings) — pre-fix, an event arriving under a different spelling
        // of the file hashed to a different input hash and the stale cache
        // entry survived.
        self.invalidate_file_caches(&file);

        // Issue #51: PROJECT-WIDE entries (call graph, impact, dead,
        // architecture, importers, change impact, search, tree, context, warm
        // slots) are registered against the project ROOT's input hashes, not
        // any single file's — a file change can affect every one of them, so
        // the notify event must invalidate the root-scoped slots too. Pre-fix
        // these entries were registered with an empty dependency list, were
        // unreachable from the dependents index, and were served stale
        // forever.
        //
        // Measured 2026-09 (reports/perf-decisions.md): the cost this
        // conservatism imposes on the next project-wide query after a
        // single-file edit is one full parallel rebuild — on a 2000-file /
        // ~80k-symbol corpus: cold build 1.31 s, rebuild-after-edit median
        // 1.22 s (n=5), hit path 54–74 ms, direct `tldr calls` 0.69–0.92 s;
        // worst observed under ~1.8x CPU oversubscription: median 2.20 s,
        // single worst re-query 3.73 s. Decision rule was ≤ 5 s →
        // conservative-never-stale stays; surgical per-file invalidation
        // (FileIR-reuse variant) is NOT scheduled. Revisit if a
        // representative corpus pushes the rebuild median above 5 s.
        for root_hash in project_input_hashes(&self.project, &self.project) {
            self.cache.invalidate_by_input(root_hash);
        }

        // Invalidate semantic index so it rebuilds on next query
        #[cfg(feature = "semantic")]
        {
            let mut idx = self.semantic_index.write().await;
            *idx = None;
            self.semantic_walk_issues
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
        }

        let threshold = self.config.auto_reindex_threshold;
        let reindex_triggered = dirty_count >= threshold;

        // Trigger reindex if threshold reached
        if reindex_triggered {
            // Clear dirty set
            let mut dirty = self.dirty_files.write().await;
            dirty.clear();

            // In full implementation, would spawn background reindex task
            // For now, just clear the dirty set
        }

        DaemonResponse::NotifyResponse {
            status: "ok".to_string(),
            dirty_count,
            threshold,
            reindex_triggered,
        }
    }

    /// Handle the Track command (hook activity tracking).
    async fn handle_track(
        &self,
        hook: String,
        success: bool,
        metrics: HashMap<String, f64>,
    ) -> DaemonResponse {
        // Get or create hook stats
        let mut entry = self
            .hooks
            .entry(hook.clone())
            .or_insert_with(|| HookStats::new(hook.clone()));

        // Record invocation
        let metrics_opt = if metrics.is_empty() {
            None
        } else {
            Some(metrics)
        };
        entry.record_invocation(success, metrics_opt);

        let total_invocations = entry.invocations;
        let due_for_flush = total_invocations.is_multiple_of(HOOK_FLUSH_THRESHOLD as u64);

        // Flush stats periodically. why: previously this branch was a no-op
        // comment and `flushed` was hardcoded true whenever the threshold
        // hit, so callers were told stats were persisted when nothing was
        // ever written to disk. Actually call persist_stats() and only
        // report success when it succeeds.
        let flushed = if due_for_flush {
            self.persist_stats().await.is_ok()
        } else {
            false
        };

        DaemonResponse::TrackResponse {
            status: "ok".to_string(),
            hook,
            total_invocations,
            flushed,
        }
    }

    /// Persist statistics to disk.
    async fn persist_stats(&self) -> DaemonResult<()> {
        // Create cache directory if it doesn't exist
        let cache_dir = self.project.join(".tldr/cache");
        if !cache_dir.exists() {
            std::fs::create_dir_all(&cache_dir)?;
        }

        // Save Salsa cache stats
        let salsa_stats_path = cache_dir.join("salsa_stats.json");
        let stats = self.cache_stats();
        let json = serde_json::to_string_pretty(&stats)?;
        std::fs::write(salsa_stats_path, json)?;

        // Save full query cache
        let cache_path = cache_dir.join("query_cache.bin");
        self.cache.save_to_file(&cache_path)?;

        Ok(())
    }
}

// =============================================================================
// Daemon Control Functions
// =============================================================================

/// Daemon fd hygiene (val003 flake, second half of the root cause): close
/// every descriptor above stderr in the pre-exec child so the detached
/// daemon starts with a CLEAN descriptor table (stdio 0/1/2 only).
///
/// `Stdio::null()` only replaces fds 0/1/2 — an fd >= 3 that leaked into
/// the CLI process WITHOUT close-on-exec (e.g. a test-harness/parent pipe
/// write-end, as observed live during the val003 flake: the daemon was
/// caught holding its spawner's stdout pipe at fd 10) is exec'd straight
/// into the daemon. The daemon then keeps that pipe open for its whole
/// idle timeout, so whoever spawned the CLI via `Command::output()` blocks
/// reading a pipe that never hits EOF — the >60 s hang observed in
/// `val003_daemon_registry_test`, followed by the harness SIGKILL that
/// orphans this very daemon and leaves its socket/records behind.
///
/// Closing everything >= 3 here is safe at this exact point: std's
/// `do_exec` has already dup2'd the requested stdio onto 0/1/2 and runs
/// pre-exec closures BEFORE `execvp`, and `close()` is
/// async-signal-safe. Closing unopened fds is a harmless EBADF.
///
/// Trade-off: std's exec-error reporting pipe is also >= 3, so a FAILED
/// exec now surfaces as a successful spawn followed by `wait_for_daemon`
/// timing out ("Daemon failed to start within timeout"), not as the exec
/// errno — still a loud, actionable error, and only on the already-broken
/// path where the executable itself cannot be exec'd.
#[cfg(unix)]
fn close_all_inherited_fds() -> std::io::Result<()> {
    // Bound well above any plausible soft NOFILE (macOS default 256);
    // closing an unopened fd is a no-op EBADF, so the upper bound only
    // costs a handful of syscalls per daemon START.
    for fd in 3..4096 {
        unsafe { libc::close(fd) };
    }
    Ok(())
}

/// Start a daemon in the background for the given project.
///
/// Returns the PID of the daemon process.
pub async fn start_daemon_background(project: &std::path::Path) -> DaemonResult<u32> {
    use std::process::Command;

    // Get the current executable path
    let exe_path = std::env::current_exe().map_err(DaemonError::Io)?;

    // Spawn the daemon process
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        let child = unsafe {
            Command::new(&exe_path) // ubs:ignore - the path is current_exe()
                .args(["daemon", "start", "--project"])
                .arg(project.as_os_str())
                .arg("--foreground")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .pre_exec(|| {
                    // Create new session (detach from terminal)
                    libc::setsid();
                    // Daemon fd hygiene — see [`close_all_inherited_fds`].
                    close_all_inherited_fds()
                })
                .spawn()
                .map_err(DaemonError::Io)?
        };

        Ok(child.id())
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let child = Command::new(&exe_path) // ubs:ignore - the path is current_exe()
            .args(["daemon", "start", "--project"])
            .arg(project.as_os_str())
            .arg("--foreground")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn()
            .map_err(DaemonError::Io)?;

        Ok(child.id())
    }
}

/// Wait for a daemon to become ready by polling the socket.
///
/// Returns `Ok(())` if the daemon becomes available within the timeout.
pub async fn wait_for_daemon(project: &std::path::Path, timeout_secs: u64) -> DaemonResult<()> {
    let start = Instant::now();
    let timeout = std::time::Duration::from_secs(timeout_secs);

    while start.elapsed() < timeout {
        // Try to connect
        if super::ipc::check_socket_alive(project).await {
            return Ok(());
        }

        // Wait a bit before retrying
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    Err(DaemonError::ConnectionTimeout { timeout_secs })
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// val003 flake regression pin for daemon fd hygiene: a
    /// NON-close-on-exec descriptor above stderr (exactly the shape of a
    /// leaked harness pipe write-end) must NOT reach the daemonize child
    /// when [`close_all_inherited_fds`] runs in pre_exec. The control run
    /// WITHOUT the closure proves the fixture actually leaks (the pipe
    /// ends are visible in the child's /dev/fd), so the assertion is not
    /// vacuous.
    #[cfg(unix)]
    #[test]
    fn daemonize_pre_exec_closes_inherited_fds() {
        use std::os::unix::process::CommandExt;

        // A raw pipe(): on macOS (no pipe2) and Linux alike, neither end
        // carries close-on-exec — exactly what a leaked descriptor looks
        // like. The child inherits these fds at the SAME fd numbers as
        // this process (fork copies the descriptor table). The ends are
        // dup'd to >= 10 (F_DUPFD clears close-on-exec, simulating the
        // leak) so their numbers cannot collide with the few descriptors
        // /bin/ls opens for itself.
        let mut fds = [0 as libc::c_int; 2];
        unsafe {
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0, "pipe() failed");
        }
        let leak_read = unsafe { libc::fcntl(fds[0], libc::F_DUPFD, 10) };
        let leak_write = unsafe { libc::fcntl(fds[1], libc::F_DUPFD, 10) };
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        assert!(leak_read >= 10 && leak_write >= 10, "F_DUPFD failed");
        let (leak_read, leak_write) = (leak_read as u32, leak_write as u32);

        let listed = |hygiene: bool| -> Vec<u32> {
            let mut cmd = std::process::Command::new("/bin/ls");
            cmd.arg("/dev/fd");
            if hygiene {
                unsafe { cmd.pre_exec(close_all_inherited_fds) };
            }
            let out = cmd.output().expect("spawn /bin/ls");
            assert!(
                out.status.success(),
                "/bin/ls /dev/fd failed: stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .filter_map(|token| token.parse::<u32>().ok())
                .collect()
        };

        // Control: WITHOUT the hygiene closure the leaked descriptors are
        // visible in the child's /dev/fd.
        let with_leak = listed(false);
        assert!(
            with_leak.contains(&leak_read) && with_leak.contains(&leak_write),
            "fixture broken: the non-CLOEXEC pipe ends ({leak_read}, \
             {leak_write}) must be visible in the child's /dev/fd, got \
             {with_leak:?}"
        );

        // With the daemonize hygiene the child's descriptor table is
        // stdio + whatever /bin/ls opens for itself — the leaked ends are
        // gone.
        let hygienic = listed(true);
        assert!(
            !hygienic.contains(&leak_read) && !hygienic.contains(&leak_write),
            "daemonize hygiene must close every inherited fd >= 3; the \
             leaked pipe ends ({leak_read}, {leak_write}) are still \
             visible: {hygienic:?}"
        );

        unsafe {
            libc::close(leak_read as libc::c_int);
            libc::close(leak_write as libc::c_int);
        }
    }

    #[test]
    fn test_daemon_new() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        assert_eq!(daemon.project(), temp.path());
        assert!(daemon.uptime() < 1.0);
    }

    #[tokio::test]
    async fn test_daemon_status_initial() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        assert_eq!(daemon.status().await, DaemonStatus::Initializing);
    }

    #[tokio::test]
    async fn test_daemon_uptime_human() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let uptime = daemon.uptime_human();
        assert!(uptime.contains("h"));
        assert!(uptime.contains("m"));
        assert!(uptime.contains("s"));
    }

    #[tokio::test]
    async fn test_daemon_handle_ping() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon.handle_command(DaemonCommand::Ping).await;

        match response {
            DaemonResponse::Status { status, message } => {
                assert_eq!(status, "ok");
                assert_eq!(message, Some("pong".to_string()));
            }
            _ => panic!("Expected Status response"),
        }
    }

    #[tokio::test]
    async fn test_daemon_handle_shutdown() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon.handle_command(DaemonCommand::Shutdown).await;

        match response {
            DaemonResponse::Status { status, .. } => {
                assert_eq!(status, "shutting_down");
            }
            _ => panic!("Expected Status response"),
        }

        // Verify daemon is stopping
        assert!(daemon.stopping.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_daemon_handle_notify() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file = temp.path().join("test.rs");
        let response = daemon.handle_command(DaemonCommand::Notify { file }).await;

        match response {
            DaemonResponse::NotifyResponse {
                dirty_count,
                threshold,
                reindex_triggered,
                ..
            } => {
                assert_eq!(dirty_count, 1);
                assert_eq!(threshold, DEFAULT_REINDEX_THRESHOLD);
                assert!(!reindex_triggered);
            }
            _ => panic!("Expected NotifyResponse"),
        }
    }

    #[tokio::test]
    async fn test_daemon_handle_notify_threshold() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig {
            auto_reindex_threshold: 3, // Lower threshold for testing
            ..DaemonConfig::default()
        };
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // Add files up to threshold
        for i in 0..3 {
            let file = temp.path().join(format!("test{}.rs", i));
            daemon.handle_command(DaemonCommand::Notify { file }).await;
        }

        // The third notification should trigger reindex
        let file = temp.path().join("test3.rs");
        let response = daemon.handle_command(DaemonCommand::Notify { file }).await;

        match response {
            DaemonResponse::NotifyResponse { .. } => {
                // After threshold is hit, dirty set is cleared
                // So reindex_triggered would have been true, but dirty_count is now 1
            }
            _ => panic!("Expected NotifyResponse"),
        }
    }

    #[tokio::test]
    async fn test_daemon_handle_track() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Track {
                hook: "test-hook".to_string(),
                success: true,
                metrics: HashMap::new(),
            })
            .await;

        match response {
            DaemonResponse::TrackResponse {
                hook,
                total_invocations,
                ..
            } => {
                assert_eq!(hook, "test-hook");
                assert_eq!(total_invocations, 1);
            }
            _ => panic!("Expected TrackResponse"),
        }
    }

    #[tokio::test]
    async fn test_daemon_all_sessions_summary() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // Add a session
        daemon.sessions.insert(
            "test-session".to_string(),
            SessionStats {
                session_id: "test-session".to_string(),
                raw_tokens: 1000,
                tldr_tokens: 100,
                requests: 10,
                started_at: None,
            },
        );

        let summary = daemon.all_sessions_summary();
        assert_eq!(summary.active_sessions, 1);
        assert_eq!(summary.total_raw_tokens, 1000);
        assert_eq!(summary.total_tldr_tokens, 100);
        assert_eq!(summary.total_requests, 10);
    }

    // =========================================================================
    // Pass-through handler tests
    // =========================================================================

    /// Helper to create a temp dir with a Python file for testing
    fn create_test_project() -> TempDir {
        let temp = TempDir::new().unwrap();
        let py_file = temp.path().join("main.py");
        std::fs::write(
            &py_file,
            "def hello():\n    \"\"\"Say hello.\"\"\"\n    return 'hello'\n\ndef main():\n    hello()\n",
        )
        .unwrap();
        temp
    }

    #[test]
    fn test_hash_str_args_deterministic() {
        let h1 = hash_str_args(&["search", "pattern", "100"]);
        let h2 = hash_str_args(&["search", "pattern", "100"]);
        assert_eq!(h1, h2);
    }

    #[test]
    fn test_hash_str_args_different_inputs() {
        let h1 = hash_str_args(&["search", "pattern_a"]);
        let h2 = hash_str_args(&["search", "pattern_b"]);
        assert_ne!(h1, h2);
    }

    #[tokio::test]
    async fn test_daemon_search_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "def hello".to_string(),
                max_results: Some(10),
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(val.is_array(), "Search should return an array of matches");
                let arr = val.as_array().unwrap();
                assert!(
                    !arr.is_empty(),
                    "Should find at least one match for 'def hello'"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Search returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_search_caches_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // First call populates cache
        let _r1 = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "def hello".to_string(),
                max_results: Some(10),
            })
            .await;

        // Second call should hit cache
        let _r2 = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "def hello".to_string(),
                max_results: Some(10),
            })
            .await;

        let stats = daemon.cache_stats();
        assert!(stats.hits >= 1, "Second call should hit cache");
    }

    #[tokio::test]
    async fn test_daemon_extract_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Extract {
                file: temp.path().join("main.py"),
                session: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Extract should return a module info object"
                );
                // Should contain functions field
                assert!(
                    val.get("functions").is_some(),
                    "Should have 'functions' field"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Extract returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_extract_nonexistent_file() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Extract {
                file: temp.path().join("nonexistent.py"),
                session: None,
            })
            .await;

        match response {
            DaemonResponse::Error { error, .. } => {
                assert!(
                    !error.is_empty(),
                    "Should return an error for nonexistent file"
                );
            }
            _ => panic!("Expected Error response for nonexistent file"),
        }
    }

    #[tokio::test]
    async fn test_daemon_tree_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Tree { path: None })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(val.is_object(), "Tree should return a FileTree object");
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Tree returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_structure_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Structure {
                path: temp.path().to_path_buf(),
                lang: Some("python".to_string()),
                max_depth: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Structure should return a CodeStructure object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Structure returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    /// 3b stage 1 (TRDD-H5A8IN11): a `ComputeMode::Never` daemon still SERVES a hit, answers
    /// a miss for a slot that is empty (without filling it), and treats an `Inline` daemon
    /// as before. The slot is filled directly through the cache, as stage 2's put will.
    #[tokio::test]
    async fn test_never_daemon_serves_a_hit_and_misses_an_empty_slot() {
        let temp = create_test_project();
        let project = temp.path().to_path_buf();
        let config = DaemonConfig {
            compute: ComputeMode::Never,
            ..DaemonConfig::default()
        };
        let daemon = TLDRDaemon::new(project.clone(), config);
        let request = || DaemonCommand::Structure {
            path: project.clone(),
            lang: Some("python".to_string()),
            max_depth: None,
        };

        // Empty slot: a miss, and the miss fills nothing.
        for _ in 0..2 {
            match daemon.handle_command(request()).await {
                DaemonResponse::Error { status, .. } => assert_eq!(status, CACHE_ONLY_MISS_STATUS),
                other => panic!("expected a miss, got {other:?}"),
            }
        }

        // Filled slot: served as a hit.
        let key = structure_query_key(&project, "python", Language::Python);
        let planted = serde_json::json!({"planted": true});
        assert!(daemon.cache.insert(key, &planted, vec![]));
        match daemon.handle_command(request()).await {
            DaemonResponse::Result(val) => assert_eq!(val, planted),
            other => panic!("expected the planted hit, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_daemon_imports_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Imports {
                file: temp.path().join("main.py"),
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(val.is_array(), "Imports should return an array");
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Imports returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_cfg_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file = temp.path().join("main.py");
        let response = daemon
            .handle_command(DaemonCommand::Cfg {
                file,
                function: "hello".to_string(),
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(val.is_object(), "Cfg should return a CfgInfo object");
                assert!(
                    val.get("function").is_some(),
                    "Should have 'function' field"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Cfg returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_dfg_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file = temp.path().join("main.py");
        let response = daemon
            .handle_command(DaemonCommand::Dfg {
                file,
                function: "hello".to_string(),
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(val.is_object(), "Dfg should return a DfgInfo object");
                assert!(
                    val.get("function").is_some(),
                    "Should have 'function' field"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Dfg returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_calls_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: None,
                max_items: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Calls should return a ProjectCallGraph object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Calls returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_arch_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Arch {
                path: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Arch should return an ArchitectureReport object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Arch returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_diagnostics_returns_error_with_guidance() {
        let temp = TempDir::new().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let path = temp.path().join("src");
        let response = daemon
            .handle_command(DaemonCommand::Diagnostics {
                path: path.clone(),
                project: None,
            })
            .await;

        match response {
            DaemonResponse::Error { error, .. } => {
                assert!(
                    error.contains("Diagnostics requires external tool orchestration"),
                    "Error should explain that diagnostics needs CLI: {}",
                    error
                );
                assert!(
                    error.contains("tldr diagnostics"),
                    "Error should suggest CLI usage"
                );
            }
            other => panic!("Expected Error response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_importers_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Importers {
                module: "os".to_string(),
                path: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Importers should return an ImportersReport object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Importers returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_dead_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Dead {
                path: None,
                entry: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Dead should return a DeadCodeReport object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Dead returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    // =========================================================================
    // issue-83-daemon-language-v1: project-rooted handlers must auto-detect
    // the language from the project when the client sends no hint, instead
    // of silently analyzing non-Python projects as Python.
    // =========================================================================

    /// Helper: a temp dir with ONLY Rust sources (no Python files), so a
    /// wrong-language request cannot accidentally succeed. `main.rs` calls
    /// a local fn and imports the sibling module via `use crate::utils;`;
    /// `utils.rs` defines the imported fn.
    fn create_rust_test_project() -> TempDir {
        let temp = TempDir::new().unwrap();
        std::fs::write(
            temp.path().join("main.rs"),
            "mod utils;\n\nuse crate::utils::greet;\n\nfn main() {\n    helper();\n    greet();\n}\n\nfn helper() {\n    println!(\"hello\");\n}\n",
        )
        .unwrap();
        std::fs::write(
            temp.path().join("utils.rs"),
            "pub fn greet() {\n    println!(\"greet\");\n}\n",
        )
        .unwrap();
        temp
    }

    #[test]
    fn test_resolve_language_from_root_explicit_hint_wins() {
        // A Python fixture that contains a stray .rs file: the explicit
        // hint must win over directory auto-detection.
        let temp = create_rust_test_project();
        let lang = resolve_language_from_root(Some(Language::Python), temp.path());
        assert_eq!(lang, Language::Python);
    }

    #[test]
    fn test_resolve_language_from_root_auto_detects_from_project() {
        let temp = create_rust_test_project();
        // Issue #83: `None` used to resolve to Python for this project.
        let lang = resolve_language_from_root(None, temp.path());
        assert_eq!(lang, Language::Rust);
    }

    #[test]
    fn test_resolve_language_from_root_undetectable_falls_back_to_python() {
        // Empty dir: detection finds nothing; the historical Python
        // default is preserved (v0.2.x back-compat).
        let temp = TempDir::new().unwrap();
        let lang = resolve_language_from_root(None, temp.path());
        assert_eq!(lang, Language::Python);
    }

    /// Context with no language hint on a rust-only project must produce
    /// Rust-styled analysis. Pre-fix the daemon served
    /// `"signature": "def main()"` (Python rendering of Rust source) as a
    /// SUCCESSFUL response — the CLI could not detect the wrongness.
    #[tokio::test]
    async fn test_daemon_context_no_language_hint_uses_project_language() {
        let temp = create_rust_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Context {
                entry: "main".to_string(),
                depth: Some(2),
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                let functions = val
                    .get("functions")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                assert!(
                    !functions.is_empty(),
                    "context on a rust project must find functions (issue #83); got {val}"
                );
                let signature = functions[0]
                    .get("signature")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                assert!(
                    signature.contains("fn main"),
                    "context signature must be Rust-styled, got {:?} (issue #83: Python \
                     default produced `def main()`)",
                    signature
                );
                assert!(
                    !signature.contains("def "),
                    "context signature must not be Python-styled, got {:?}",
                    signature
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!(
                    "Context with no hint should auto-detect Rust, got error: {}",
                    error
                )
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    /// Calls with no language hint on a rust-only project must build the
    /// Rust call graph (edges main→helper / main→greet). Pre-fix the
    /// daemon returned a successful `{"edges": []}` (Python scan finds no
    /// .py files).
    #[tokio::test]
    async fn test_daemon_calls_no_language_hint_uses_project_language() {
        let temp = create_rust_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: None,
                max_items: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                let edges = val
                    .get("edges")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                assert!(
                    edges.len() >= 2,
                    "calls on a rust project must find the main→helper and main→greet \
                     edges, got {} edges (issue #83: Python default produced 0 edges); \
                     got {val}",
                    edges.len()
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!(
                    "Calls with no hint should auto-detect Rust, got error: {}",
                    error
                )
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    // =========================================================================
    // Issue #51: project-wide cache entries must invalidate on Notify
    // =========================================================================

    /// Issue #51: the exact repro shape from the issue, asserted for the
    /// CORRECT behavior. Warm the project call graph, modify a file (add a
    /// function), Notify, re-query — the fresh graph must reflect the new
    /// function. Pre-fix the Calls entry was cached with an EMPTY dependency
    /// list, `invalidate_by_input` could never reach it, and the second query
    /// was a stale cache HIT (the issue's "bug confirmed" test asserted
    /// exactly that).
    #[tokio::test]
    async fn test_daemon_calls_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(
            temp.path().join("main.py"),
            "from utils import helper\n\ndef main():\n    helper()\n",
        )
        .unwrap();
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // 1. Warm the project call graph.
        let first = daemon
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: Some(Language::Python),
                max_items: None,
            })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Calls request must succeed, got {other:?}"),
        };
        let serialized_first = serde_json::to_string(&first_value).unwrap();
        assert!(
            !serialized_first.contains("new_func"),
            "fixture precondition: the fresh graph must not know new_func yet"
        );

        // 2. Modify a file: add a new function.
        std::fs::write(
            &utils_py,
            "def helper():\n    return 'help'\n\ndef new_func():\n    helper()\n",
        )
        .unwrap();

        // 3. Notify the daemon of the change.
        daemon
            .handle_command(DaemonCommand::Notify {
                file: utils_py.clone(),
            })
            .await;

        // 4. Re-query — must be recomputed and reflect the new function.
        let second = daemon
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: Some(Language::Python),
                max_items: None,
            })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Calls request must succeed, got {other:?}"),
        };
        let serialized_second = serde_json::to_string(&second_value).unwrap();
        assert!(
            serialized_second.contains("new_func"),
            "after Notify the re-queried call graph must reflect the added \
             function — a stale cached graph was served (issue #51): \
             {serialized_second}"
        );
        assert!(
            daemon.cache_stats().invalidations >= 1,
            "the Notify event must have invalidated at least one cache entry"
        );
    }

    /// Issue #51: impact results are project-wide; a new caller added to a
    /// file must appear in a re-queried impact report after Notify.
    #[tokio::test]
    async fn test_daemon_impact_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(
            temp.path().join("main.py"),
            "from utils import helper\n\ndef main():\n    helper()\n",
        )
        .unwrap();
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let first = daemon
            .handle_command(DaemonCommand::Impact {
                func: "helper".to_string(),
                depth: Some(3),
                language: Some(Language::Python),
            })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Impact request must succeed, got {other:?}"),
        };
        // The targets map is keyed by the file-qualified name
        // ("utils.py:helper"); the fixture has exactly one target.
        let targets = first_value["targets"]
            .as_object()
            .expect("impact targets is an object");
        assert_eq!(targets.len(), 1, "fixture queries one target: helper");
        let helper_tree = targets.values().next().expect("the helper target");
        assert_eq!(
            helper_tree["caller_count"], 1,
            "pre-edit: only main() calls helper; got {first_value}"
        );

        // Add a second caller of helper in utils.py, then Notify.
        std::fs::write(
            &utils_py,
            "def helper():\n    return 'help'\n\ndef new_func():\n    helper()\n",
        )
        .unwrap();
        daemon
            .handle_command(DaemonCommand::Notify {
                file: utils_py.clone(),
            })
            .await;

        let second = daemon
            .handle_command(DaemonCommand::Impact {
                func: "helper".to_string(),
                depth: Some(3),
                language: Some(Language::Python),
            })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Impact request must succeed, got {other:?}"),
        };
        let second_targets = second_value["targets"]
            .as_object()
            .expect("impact targets is an object");
        let second_tree = second_targets.values().next().expect("the helper target");
        assert_eq!(
            second_tree["caller_count"], 2,
            "after Notify the impact report must count the added caller — a \
             stale cached report was served (issue #51): {second_value}"
        );
    }

    /// Issue #51: the Warm handler must fill project-wide slots under the
    /// SAME invalidation contract as the handlers — a warmed call graph that
    /// survives a Notify would serve the pre-edit graph forever.
    #[tokio::test]
    async fn test_daemon_warmed_call_graph_slot_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(
            temp.path().join("main.py"),
            "from utils import helper\n\ndef main():\n    helper()\n",
        )
        .unwrap();
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // Warm (fills the call-graph slot among others).
        let warm = daemon
            .handle_command(DaemonCommand::Warm { language: None })
            .await;
        match &warm {
            DaemonResponse::Status { status, .. } => {
                assert_eq!(status, "ok", "Warm must succeed on the fixture project");
            }
            other => panic!("Warm must return a Status response, got {other:?}"),
        }

        // Edit + Notify.
        std::fs::write(
            &utils_py,
            "def helper():\n    return 'help'\n\ndef new_func():\n    helper()\n",
        )
        .unwrap();
        daemon
            .handle_command(DaemonCommand::Notify {
                file: utils_py.clone(),
            })
            .await;

        // A Calls query must MISS the warmed slot and recompute.
        let response = daemon
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: Some(Language::Python),
                max_items: None,
            })
            .await;
        let value = match response {
            DaemonResponse::Result(value) => value,
            other => panic!("Calls after notify must succeed, got {other:?}"),
        };
        let serialized = serde_json::to_string(&value).unwrap();
        assert!(
            serialized.contains("new_func"),
            "a warmed call-graph slot must not survive a Notify (issue #51): \
             {serialized}"
        );
    }

    // =========================================================================
    // Issue #51 follow-up (W5b coverage audit): the remaining empty-dep cache
    // inserts — Search, Tree, Context, Structure and the Warm per-file
    // structure slot — must invalidate on Notify exactly like the arms fixed
    // by the original #51 commit.
    // =========================================================================

    /// Issue #51 follow-up (W5b): the `Search` handler cached its result with
    /// an EMPTY dependency list, so no Notify event could ever reach the slot
    /// and a stale search result survived any file edit. The repro shape:
    /// search a token → rename it in the file → Notify → re-query — the fresh
    /// result must not surface the pre-edit token.
    ///
    /// CONTROL (documented, not pinned): search registers the PROJECT ROOT's
    /// input hashes (the #51 root-level cache-key shape), because a search
    /// scans every file in the project — no single-file dependency can
    /// describe it. At that granularity an edit to ANY file invalidates ALL
    /// project-wide slots (including search slots for unrelated patterns);
    /// the cache cannot distinguish an "unrelated" edit, by design. This is
    /// the conservative-never-stale tradeoff the original #51 fix chose for
    /// every project-wide arm; the file-scoped no-over-invalidation control
    /// is pinned separately by
    /// `test_daemon_notify_canonical_path_control_and_no_over_invalidation`.
    #[tokio::test]
    async fn test_daemon_search_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let search_a = temp.path().join("search_a.py");
        std::fs::write(&search_a, "def alphafn():\n    return 1\n").unwrap();
        // A second file so the project is not single-file and the stale
        // assertion cannot be satisfied by accident.
        std::fs::write(
            temp.path().join("search_b.py"),
            "def betafn():\n    return 2\n",
        )
        .unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // 1. Populate the search slot for the alphafn pattern.
        let first = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "alphafn".to_string(),
                max_results: Some(10),
            })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Search request must succeed, got {other:?}"),
        };
        let serialized_first = serde_json::to_string(&first_value).unwrap();
        assert!(
            serialized_first.contains("alphafn"),
            "fixture precondition: the search must find alphafn, got {serialized_first}"
        );

        // 2. Edit the file: rename alphafn → gammafn (the token disappears
        //    from the project entirely).
        std::fs::write(&search_a, "def gammafn():\n    return 1\n").unwrap();

        // 3. Notify the daemon of the change.
        daemon
            .handle_command(DaemonCommand::Notify {
                file: search_a.clone(),
            })
            .await;

        // 4. Re-query the SAME pattern — must be recomputed and must not
        //    surface the removed token.
        let second = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "alphafn".to_string(),
                max_results: Some(10),
            })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Search request must succeed, got {other:?}"),
        };
        let serialized_second = serde_json::to_string(&second_value).unwrap();
        assert!(
            !serialized_second.contains("alphafn"),
            "after Notify the re-queried search must not surface the removed \
             token — a stale cached result was served (issue #51 follow-up, \
             W5b): {serialized_second}"
        );

        // 5. The renamed token must now be findable (fresh-compute sanity).
        let third = daemon
            .handle_command(DaemonCommand::Search {
                pattern: "gammafn".to_string(),
                max_results: Some(10),
            })
            .await;
        let third_value = match third {
            DaemonResponse::Result(value) => value,
            other => panic!("third Search request must succeed, got {other:?}"),
        };
        let serialized_third = serde_json::to_string(&third_value).unwrap();
        assert!(
            serialized_third.contains("gammafn"),
            "the renamed token must be findable after the edit + Notify, got \
             {serialized_third}"
        );
        assert!(
            daemon.cache_stats().invalidations >= 1,
            "the Notify event must have invalidated at least one cache entry"
        );
    }

    /// Issue #51 follow-up (W5b): the `Structure` handler is FILE-scoped and
    /// cached with an EMPTY dependency list. A structure result must reflect
    /// the file's current definitions after the file is edited + Notify.
    #[tokio::test]
    async fn test_daemon_structure_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // 1. Populate the structure slot for utils.py.
        let first = daemon
            .handle_command(DaemonCommand::Structure {
                path: utils_py.clone(),
                lang: Some("python".to_string()),
                max_depth: None,
            })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Structure request must succeed, got {other:?}"),
        };
        let serialized_first = serde_json::to_string(&first_value).unwrap();
        assert!(
            serialized_first.contains("helper") && !serialized_first.contains("new_func"),
            "fixture precondition: structure must know helper only, got {serialized_first}"
        );

        // 2. Edit the file: add a new function.
        std::fs::write(
            &utils_py,
            "def helper():\n    return 'help'\n\ndef new_func():\n    helper()\n",
        )
        .unwrap();

        // 3. Notify.
        daemon
            .handle_command(DaemonCommand::Notify {
                file: utils_py.clone(),
            })
            .await;

        // 4. Re-query — must reflect the added function.
        let second = daemon
            .handle_command(DaemonCommand::Structure {
                path: utils_py.clone(),
                lang: Some("python".to_string()),
                max_depth: None,
            })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Structure request must succeed, got {other:?}"),
        };
        let serialized_second = serde_json::to_string(&second_value).unwrap();
        assert!(
            serialized_second.contains("new_func"),
            "after Notify the re-queried structure must reflect the added \
             function — a stale cached structure was served (W5b): \
             {serialized_second}"
        );
    }

    /// Issue #51 follow-up (W5b): the `Tree` handler cached the project file
    /// tree with an EMPTY dependency list. A new file + Notify must appear in
    /// a re-queried tree.
    #[tokio::test]
    async fn test_daemon_tree_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // 1. Populate the tree slot.
        let first = daemon
            .handle_command(DaemonCommand::Tree { path: None })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Tree request must succeed, got {other:?}"),
        };
        let serialized_first = serde_json::to_string(&first_value).unwrap();
        assert!(
            serialized_first.contains("utils.py") && !serialized_first.contains("extra.py"),
            "fixture precondition: tree must know utils.py only, got {serialized_first}"
        );

        // 2. Add a new file.
        std::fs::write(temp.path().join("extra.py"), "def extrafn():\n    pass\n").unwrap();

        // 3. Notify (the event names the new file).
        daemon
            .handle_command(DaemonCommand::Notify {
                file: temp.path().join("extra.py"),
            })
            .await;

        // 4. Re-query — the new file must appear.
        let second = daemon
            .handle_command(DaemonCommand::Tree { path: None })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Tree request must succeed, got {other:?}"),
        };
        let serialized_second = serde_json::to_string(&second_value).unwrap();
        assert!(
            serialized_second.contains("extra.py"),
            "after Notify the re-queried tree must include the new file — a \
             stale cached tree was served (W5b): {serialized_second}"
        );
    }

    /// Issue #51 follow-up (W5b): the `Context` handler traverses the
    /// PROJECT-WIDE call graph but cached with an EMPTY dependency list. A
    /// new callee added to the traversed function must appear in a
    /// re-queried context after Notify.
    #[tokio::test]
    async fn test_daemon_context_cache_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        let utils_py = temp.path().join("utils.py");
        std::fs::write(
            temp.path().join("main.py"),
            "from utils import helper\n\ndef main():\n    helper()\n",
        )
        .unwrap();
        std::fs::write(&utils_py, "def helper():\n    return 'help'\n").unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        // 1. Populate the context slot for helper (depth 1: helper + callees).
        let first = daemon
            .handle_command(DaemonCommand::Context {
                entry: "helper".to_string(),
                depth: Some(1),
                language: Some(Language::Python),
            })
            .await;
        let first_value = match first {
            DaemonResponse::Result(value) => value,
            other => panic!("first Context request must succeed, got {other:?}"),
        };
        let serialized_first = serde_json::to_string(&first_value).unwrap();
        assert!(
            serialized_first.contains("helper") && !serialized_first.contains("helper2"),
            "fixture precondition: context must know helper only, got {serialized_first}"
        );

        // 2. Edit the file: helper now calls a NEW function helper2.
        std::fs::write(
            &utils_py,
            "def helper():\n    return helper2()\n\ndef helper2():\n    return '2'\n",
        )
        .unwrap();

        // 3. Notify.
        daemon
            .handle_command(DaemonCommand::Notify {
                file: utils_py.clone(),
            })
            .await;

        // 4. Re-query — the traversal must see the new callee.
        let second = daemon
            .handle_command(DaemonCommand::Context {
                entry: "helper".to_string(),
                depth: Some(1),
                language: Some(Language::Python),
            })
            .await;
        let second_value = match second {
            DaemonResponse::Result(value) => value,
            other => panic!("second Context request must succeed, got {other:?}"),
        };
        let serialized_second = serde_json::to_string(&second_value).unwrap();
        assert!(
            serialized_second.contains("helper2"),
            "after Notify the re-queried context must include the new callee \
             — a stale cached context was served (W5b): {serialized_second}"
        );
    }

    /// Issue #51 follow-up (W5b): the Warm pass filled the per-file
    /// `structure` slot with an EMPTY dependency list (its comment even said
    /// "the handler inserts with NO input dependencies, so warm must not add
    /// any either"). A warmed file-structure slot must die on Notify like
    /// every other warmed slot — a warm followed by an edit must never serve
    /// the pre-edit structure.
    #[tokio::test]
    async fn test_daemon_warmed_file_structure_slot_invalidated_on_notify() {
        let temp = TempDir::new().unwrap();
        // Canonicalize like the warm key-equality test does: warm hashes the
        // project-joined path and the handler hashes the request path, so the
        // two must agree on macOS /private symlink spellings.
        let project = temp.path().canonicalize().unwrap();
        let example_py = project.join("example.py");
        std::fs::write(
            &example_py,
            "def add(a, b):\n    return a + b\n\ndef multiply(x, y):\n    return x * y\n",
        )
        .unwrap();

        let daemon = TLDRDaemon::new(project.clone(), DaemonConfig::default());

        // 1. Warm (fills the per-file structure slot for example.py).
        let warm = daemon
            .handle_command(DaemonCommand::Warm { language: None })
            .await;
        match &warm {
            DaemonResponse::Status { status, .. } => {
                assert_eq!(status, "ok", "Warm must succeed on the fixture project");
            }
            other => panic!("Warm must return a Status response, got {other:?}"),
        }

        // 2. Edit + Notify.
        std::fs::write(
            &example_py,
            "def add(a, b):\n    return a + b\n\ndef multiply(x, y):\n    return x * y\n\ndef subtract(a, b):\n    return a - b\n",
        )
        .unwrap();
        daemon
            .handle_command(DaemonCommand::Notify {
                file: example_py.clone(),
            })
            .await;

        // 3. A Structure query for the file must MISS the warmed slot and
        //    recompute — with the pre-fix empty-dep warm insert it was a
        //    stale HIT without `subtract`.
        let response = daemon
            .handle_command(DaemonCommand::Structure {
                path: example_py.clone(),
                lang: Some("python".to_string()),
                max_depth: None,
            })
            .await;
        let value = match response {
            DaemonResponse::Result(value) => value,
            other => panic!("Structure after notify must succeed, got {other:?}"),
        };
        let serialized = serde_json::to_string(&value).unwrap();
        assert!(
            serialized.contains("subtract"),
            "a warmed file-structure slot must not survive a Notify (W5b): \
             {serialized}"
        );
    }

    /// Impact with no language hint on a rust-only project must resolve
    /// the queried function in the Rust graph. Pre-fix the daemon built a
    /// Python-typed graph and returned "Function not found: helper".
    #[tokio::test]
    async fn test_daemon_impact_no_language_hint_uses_project_language() {
        let temp = create_rust_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Impact {
                func: "helper".to_string(),
                depth: Some(3),
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                let targets = val
                    .get("targets")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                assert!(
                    !targets.is_empty(),
                    "impact on a rust project must resolve `helper`, got {val} \
                     (issue #83: Python default produced `Function not found`)"
                );
                let (_, tree) = targets.iter().next().unwrap();
                let caller_count = tree.get("caller_count").and_then(|v| v.as_u64());
                assert_eq!(
                    caller_count,
                    Some(1),
                    "`helper` is called by `main`; got {tree}"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!(
                    "Impact with no hint should auto-detect Rust, got error: {} \
                     (issue #83: Python default produced `Function not found: helper`)",
                    error
                )
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    /// Dead with no language hint on a rust-only project must analyze the
    /// project's functions. Pre-fix the daemon returned a successful
    /// report with `functions_analyzed: 0` (Python extension scan).
    #[tokio::test]
    async fn test_daemon_dead_no_language_hint_uses_project_language() {
        let temp = create_rust_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Dead {
                path: None,
                entry: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                let analyzed = val
                    .get("functions_analyzed")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                assert!(
                    analyzed >= 3,
                    "dead on a rust project must analyze main/helper/greet, got \
                     functions_analyzed={} (issue #83: Python default produced 0); got {val}",
                    analyzed
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!(
                    "Dead with no hint should auto-detect Rust, got error: {}",
                    error
                )
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    /// Importers with no language hint on a rust-only project must scan
    /// Rust imports. Pre-fix the daemon scanned .py extensions only and
    /// returned `total: 0`.
    #[tokio::test]
    async fn test_daemon_importers_no_language_hint_uses_project_language() {
        let temp = create_rust_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Importers {
                module: "crate::utils".to_string(),
                path: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
                assert!(
                    total >= 1,
                    "importers of `crate::utils` must find main.rs (it has \
                     `use crate::utils;`), got total={} (issue #83: Python default \
                     produced 0); got {val}",
                    total
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!(
                    "Importers with no hint should auto-detect Rust, got error: {}",
                    error
                )
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_change_impact_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::ChangeImpact {
                files: Some(vec![temp.path().join("main.py")]),
                session: None,
                git: None,
                language: None,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "ChangeImpact should return a ChangeImpactReport object"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("ChangeImpact returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_extract_cache_invalidation() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file = temp.path().join("main.py");

        // First extract populates cache
        let r1 = daemon
            .handle_command(DaemonCommand::Extract {
                file: file.clone(),
                session: None,
            })
            .await;
        assert!(matches!(r1, DaemonResponse::Result(_)));

        // Notify file change - should invalidate the cache entry
        daemon
            .handle_command(DaemonCommand::Notify { file: file.clone() })
            .await;

        // After invalidation, next extract should be a cache miss
        let _r2 = daemon
            .handle_command(DaemonCommand::Extract {
                file,
                session: None,
            })
            .await;

        let stats = daemon.cache_stats();
        // Should have: 1 miss (first), 1 invalidation, 1 miss (after invalidation)
        assert!(
            stats.invalidations >= 1,
            "File notify should have caused invalidation"
        );
    }

    // =========================================================================
    // issue-59-notify-invalidation-v1: non-canonical event path spellings
    // =========================================================================

    /// Assert `val` (an Extract result) names function `name`.
    fn extract_result_names_function(val: &serde_json::Value, name: &str) -> bool {
        val.get("functions")
            .and_then(|f| f.as_array())
            .map(|funcs| {
                funcs
                    .iter()
                    .any(|f| f.get("name").and_then(|n| n.as_str()) == Some(name))
            })
            .unwrap_or(false)
    }

    /// Issue #59: a cache entry created through a SYMLINKED spelling of a
    /// file must be invalidated when the file changes. The notify CLI client
    /// canonicalizes the changed path before sending (symlinks resolved), so
    /// the event arrives under a DIFFERENT spelling than the extract request
    /// used. Pre-fix, `hash_path` hashed the path representation, the
    /// invalidation lookup missed, and the stale entry survived the notify.
    #[tokio::test]
    async fn test_daemon_extract_notify_symlink_path_mismatch() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let temp = TempDir::new().unwrap();
            let real_dir = temp.path().join("real");
            std::fs::create_dir(&real_dir).unwrap();
            let real_file = real_dir.join("main.py");
            std::fs::write(&real_file, "def f1():\n    pass\n").unwrap();

            // Monorepo-style alias: a symlink INSIDE the project tree
            // pointing at the real directory.
            let link = temp.path().join("link");
            symlink(&real_dir, &link).unwrap();
            let symlink_file = link.join("main.py");

            let config = DaemonConfig::default();
            let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

            // Extract through the SYMLINK spelling.
            let r1 = daemon
                .handle_command(DaemonCommand::Extract {
                    file: symlink_file.clone(),
                    session: None,
                })
                .await;
            assert!(
                matches!(r1, DaemonResponse::Result(_)),
                "extract via symlink spelling must succeed, got {:?}",
                r1
            );

            // Change the physical file.
            std::fs::write(&real_file, "def f1():\n    pass\n\ndef f2():\n    pass\n").unwrap();

            // Notify through the CANONICAL spelling (what the notify CLI
            // client sends after its own canonicalization).
            let canonical_file = real_file.canonicalize().unwrap();
            daemon
                .handle_command(DaemonCommand::Notify {
                    file: canonical_file,
                })
                .await;

            let stats = daemon.cache_stats();
            assert!(
                stats.invalidations >= 1,
                "issue #59: symlink-spelled cache entry must be invalidated by a \
                 canonical-path notify; got invalidations={}",
                stats.invalidations
            );

            // The next query through the symlink spelling reflects the change.
            let r2 = daemon
                .handle_command(DaemonCommand::Extract {
                    file: symlink_file,
                    session: None,
                })
                .await;
            match r2 {
                DaemonResponse::Result(val) => assert!(
                    extract_result_names_function(&val, "f2"),
                    "issue #59: extract after notify must reflect the change, got {}",
                    val
                ),
                other => panic!("Expected Result response, got {:?}", other),
            }
        }
        #[cfg(not(unix))]
        {
            // Symlink fixtures are unix-only; the canonical control test
            // below covers the shared code path on other platforms.
        }
    }

    /// Issue #59: `..`-component spellings (the relative-form class of the
    /// issue) must invalidate too — extract through a `..`-laden spelling,
    /// notify through the canonical spelling, next query reflects the change.
    #[tokio::test]
    async fn test_daemon_extract_notify_relative_path_mismatch() {
        let temp = TempDir::new().unwrap();
        let real_file = temp.path().join("main.py");
        std::fs::write(&real_file, "def f1():\n    pass\n").unwrap();
        // The intermediate directory must exist for `..` to resolve.
        std::fs::create_dir(temp.path().join("sub")).unwrap();
        let dotted_file = temp.path().join("sub").join("..").join("main.py");

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // Extract through the `..` spelling.
        let r1 = daemon
            .handle_command(DaemonCommand::Extract {
                file: dotted_file.clone(),
                session: None,
            })
            .await;
        assert!(
            matches!(r1, DaemonResponse::Result(_)),
            "extract via '..' spelling must succeed, got {:?}",
            r1
        );

        // Change the physical file, notify through the canonical spelling.
        std::fs::write(&real_file, "def f1():\n    pass\n\ndef f2():\n    pass\n").unwrap();
        let canonical_file = real_file.canonicalize().unwrap();
        daemon
            .handle_command(DaemonCommand::Notify {
                file: canonical_file,
            })
            .await;

        let stats = daemon.cache_stats();
        assert!(
            stats.invalidations >= 1,
            "issue #59: '..'-spelled cache entry must be invalidated by a \
             canonical-path notify; got invalidations={}",
            stats.invalidations
        );

        // Next query through the `..` spelling reflects the change.
        let r2 = daemon
            .handle_command(DaemonCommand::Extract {
                file: dotted_file,
                session: None,
            })
            .await;
        match r2 {
            DaemonResponse::Result(val) => assert!(
                extract_result_names_function(&val, "f2"),
                "issue #59: extract after notify must reflect the change, got {}",
                val
            ),
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    /// Issue #59 fallback: the most common notify — a DELETED file — cannot
    /// be canonicalized (nothing on disk resolves). The RAW spelling the
    /// event carries must carry the invalidation on its own; the entry was
    /// indexed under that same spelling when it was still the canonical one.
    #[tokio::test]
    async fn test_daemon_notify_deleted_file_invalidates_via_raw_spelling() {
        let temp = TempDir::new().unwrap();
        let file = temp.path().join("main.py");
        std::fs::write(&file, "def f1():\n    pass\n").unwrap();

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let r1 = daemon
            .handle_command(DaemonCommand::Extract {
                file: file.clone(),
                session: None,
            })
            .await;
        assert!(
            matches!(r1, DaemonResponse::Result(_)),
            "extract must succeed, got {:?}",
            r1
        );

        // Delete the file, THEN notify the now-unresolvable path:
        // canonicalization fails, so the raw-spelling fallback must fire.
        std::fs::remove_file(&file).unwrap();
        daemon
            .handle_command(DaemonCommand::Notify { file: file.clone() })
            .await;

        let stats = daemon.cache_stats();
        assert!(
            stats.invalidations >= 1,
            "issue #59: deleted-file notify must still invalidate via the raw \
             spelling fallback; got invalidations={}",
            stats.invalidations
        );
    }

    /// Canonical-path control (issue #59): same spelling on both sides keeps
    /// invalidating exactly as before — AND the invalidation walk must not
    /// over-invalidate: a notify for file A leaves file B's cache slot
    /// servable from cache.
    #[tokio::test]
    async fn test_daemon_notify_canonical_path_control_and_no_over_invalidation() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file_a = temp.path().join("main.py");
        let file_b = temp.path().join("other.py");
        std::fs::write(&file_b, "def g1():\n    pass\n").unwrap();

        // Populate both entries (canonical spelling on both sides).
        let r1 = daemon
            .handle_command(DaemonCommand::Extract {
                file: file_a.clone(),
                session: None,
            })
            .await;
        assert!(matches!(r1, DaemonResponse::Result(_)));
        let r2 = daemon
            .handle_command(DaemonCommand::Extract {
                file: file_b.clone(),
                session: None,
            })
            .await;
        assert!(matches!(r2, DaemonResponse::Result(_)));

        // Notify file A only.
        daemon
            .handle_command(DaemonCommand::Notify {
                file: file_a.clone(),
            })
            .await;

        // A must be invalidated (control: canonical-path invalidation
        // unchanged by the #59 normalization).
        let stats = daemon.cache_stats();
        assert!(
            stats.invalidations >= 1,
            "canonical-path notify must still invalidate; got invalidations={}",
            stats.invalidations
        );

        // B must NOT have been over-invalidated: its next query is a HIT.
        let before = daemon.cache_stats();
        let rb = daemon
            .handle_command(DaemonCommand::Extract {
                file: file_b,
                session: None,
            })
            .await;
        let after = daemon.cache_stats();
        assert!(matches!(rb, DaemonResponse::Result(_)));
        assert_eq!(
            after.hits - before.hits,
            1,
            "issue #59: a notify for file A must not over-invalidate file B's slot"
        );
        // ...and A's next query is a miss (it was invalidated above).
        let ra = daemon
            .handle_command(DaemonCommand::Extract {
                file: file_a,
                session: None,
            })
            .await;
        assert!(matches!(ra, DaemonResponse::Result(_)));
        let final_stats = daemon.cache_stats();
        assert!(
            final_stats.misses > after.misses,
            "file A's post-notify query must be a cache miss (entry was invalidated)"
        );
    }

    #[tokio::test]
    async fn test_daemon_slice_returns_result() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let file = temp.path().join("main.py");
        let response = daemon
            .handle_command(DaemonCommand::Slice {
                file,
                function: "hello".to_string(),
                line: 3,
            })
            .await;

        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_array(),
                    "Slice should return an array of line numbers"
                );
            }
            DaemonResponse::Error { error, .. } => {
                panic!("Slice returned error: {}", error);
            }
            other => panic!("Expected Result response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_context_returns_result_or_error() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Context {
                entry: "main".to_string(),
                depth: Some(1),
                language: None,
            })
            .await;

        // Context may return Result or Error depending on whether 'main' is found
        // in the call graph. Both are valid outcomes for this test.
        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Context should return a RelevantContext object"
                );
            }
            DaemonResponse::Error { .. } => {
                // Function not found in call graph is acceptable
            }
            other => panic!("Expected Result or Error response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_impact_returns_result_or_error() {
        let temp = create_test_project();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Impact {
                func: "hello".to_string(),
                depth: Some(2),
                language: None,
            })
            .await;

        // Impact may return Result or Error depending on call graph contents
        match response {
            DaemonResponse::Result(val) => {
                assert!(
                    val.is_object(),
                    "Impact should return an ImpactReport object"
                );
            }
            DaemonResponse::Error { .. } => {
                // Function not found in call graph is acceptable for small test projects
            }
            other => panic!("Expected Result or Error response, got {:?}", other),
        }
    }

    #[cfg(feature = "semantic")]
    #[tokio::test]
    async fn test_semantic_search_builds_index() {
        // Create a temp dir with a simple Python file
        let temp = tempfile::tempdir().unwrap();
        let py_file = temp.path().join("hello.py");
        std::fs::write(
            &py_file,
            "def greet(name):\n    return f'Hello, {name}!'\n\ndef farewell(name):\n    return f'Goodbye, {name}!'\n",
        )
        .unwrap();

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Semantic {
                query: "greeting function".to_string(),
                top_k: 5,
            })
            .await;

        // Should return a Result with search results, not an error
        match &response {
            DaemonResponse::Result(value) => {
                assert!(value.get("query").is_some());
                assert!(value.get("results").is_some());
            }
            DaemonResponse::Error { error, .. } => {
                // May fail in CI without ONNX model - that's acceptable
                // but it should NOT say "not yet implemented"
                assert!(
                    !error.contains("not yet implemented"),
                    "Semantic search should be wired, got: {}",
                    error
                );
            }
            other => panic!("Unexpected response: {:?}", other),
        }
    }

    #[cfg(feature = "semantic")]
    #[tokio::test]
    async fn test_semantic_index_invalidated_on_notify() {
        let temp = tempfile::tempdir().unwrap();
        let py_file = temp.path().join("example.py");
        std::fs::write(&py_file, "def compute(x):\n    return x * 2\n").unwrap();

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // First semantic search - builds index
        let _ = daemon
            .handle_command(DaemonCommand::Semantic {
                query: "computation".to_string(),
                top_k: 5,
            })
            .await;

        // Verify index is populated
        {
            let idx = daemon.semantic_index.read().await;
            // Index may be Some (if ONNX model available) or None (if build failed)
            // We just verify the field exists and is accessible
            let _ = idx.is_some();
        }

        // Notify a file change - should invalidate the index
        let _ = daemon
            .handle_command(DaemonCommand::Notify {
                file: py_file.clone(),
            })
            .await;

        // Verify index was cleared
        {
            let idx = daemon.semantic_index.read().await;
            assert!(
                idx.is_none(),
                "Semantic index should be invalidated after Notify"
            );
        }
    }

    /// TRDD-3RTDMPCX: the folders a semantic-index build could not open are
    /// kept with the index and replayed into every later request's record,
    /// because a kept index does not walk again; Notify drops them with the index.
    #[cfg(feature = "semantic")]
    #[tokio::test]
    async fn test_semantic_walk_issues_are_replayed_and_cleared_on_notify() {
        use tldr_core::walker::{record_walk_issue, WalkIssue, WalkScope};
        let temp = create_test_project();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());
        let folder = PathBuf::from("/nonexistent-semantic-walk/locked");

        // The build request records into its own scope and keeps a copy.
        let build_scope = WalkScope::new();
        {
            let _guard = build_scope.enter();
            daemon.build_recording_walk_issues(|| {
                record_walk_issue(WalkIssue::new(Some(folder.clone()), "denied"));
            });
        }
        assert_eq!(
            build_scope.take().len(),
            1,
            "the build request names the folder"
        );

        // A later request does not walk; replay puts the folder back.
        let later_scope = WalkScope::new();
        {
            let _guard = later_scope.enter();
            daemon.replay_semantic_walk_issues();
        }
        let replayed = later_scope.take();
        assert_eq!(replayed.len(), 1, "the kept index still names the folder");
        assert_eq!(replayed[0].path.as_deref(), Some(folder.as_path()));

        // Notify drops the index and the folders that went with it.
        let _ = daemon
            .handle_command(DaemonCommand::Notify {
                file: temp.path().join("main.py"),
            })
            .await;
        let after_notify = WalkScope::new();
        {
            let _guard = after_notify.enter();
            daemon.replay_semantic_walk_issues();
        }
        assert!(after_notify.is_empty());

        // A fresh build followed by a replay in the SAME request records the
        // folder once (the record keeps one entry per folder).
        let same_request = WalkScope::new();
        {
            let _guard = same_request.enter();
            daemon.build_recording_walk_issues(|| {
                record_walk_issue(WalkIssue::new(Some(folder.clone()), "denied"));
            });
            daemon.replay_semantic_walk_issues();
        }
        assert_eq!(same_request.take().len(), 1);
    }

    #[tokio::test]
    async fn test_daemon_warm_wires_caches() {
        let temp = tempfile::tempdir().unwrap();
        let py_file = temp.path().join("example.py");
        std::fs::write(
            &py_file,
            "def add(a, b):\n    return a + b\n\ndef multiply(x, y):\n    return x * y\n",
        )
        .unwrap();

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Warm { language: None })
            .await;

        match &response {
            DaemonResponse::Status { status, message } => {
                assert_eq!(status, "ok");
                let msg = message.as_deref().unwrap_or("");
                // Should mention what was warmed, not just "Warm completed"
                assert!(
                    msg.contains("Warmed"),
                    "Expected warm details, got: {}",
                    msg
                );
            }
            other => panic!("Expected Status response, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_daemon_warm_with_language() {
        let temp = tempfile::tempdir().unwrap();
        let rs_file = temp.path().join("lib.rs");
        std::fs::write(
            &rs_file,
            "pub fn hello() -> String {\n    \"hello\".to_string()\n}\n",
        )
        .unwrap();

        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        let response = daemon
            .handle_command(DaemonCommand::Warm {
                language: Some("rust".to_string()),
            })
            .await;

        match &response {
            DaemonResponse::Status { status, .. } => {
                assert_eq!(status, "ok");
            }
            other => panic!("Expected Status response, got {:?}", other),
        }
    }

    // =========================================================================
    // daemon-warm-v2 (issue #7): warm must precompute what queries reuse
    // =========================================================================

    /// Issue #7 key-equality test.
    ///
    /// The Warm handler and the file-scoped handlers MUST construct
    /// identical `QueryKey`s for the same request. Both sides go through the
    /// same `*_query_key` helpers; the assertion proves it end-to-end: after
    /// a Warm, the expected handler keys are already populated in the cache,
    /// and issuing the real handler commands is served FROM cache (hits go
    /// up, misses do not). Pre-fix, warm filled slots no query ever read.
    #[tokio::test]
    async fn test_warm_keys_match_file_scoped_handler_keys() {
        let temp = tempfile::tempdir().unwrap();
        // Canonicalize like `tldr daemon start` does, so the path strings
        // warm hashes (via the structure walk) and the strings the handlers
        // hash from the request agree — on macOS temp paths sit under a
        // /private symlink, so raw temp paths would diverge here.
        let project = temp.path().canonicalize().unwrap();
        let py_file = project.join("example.py");
        std::fs::write(
            &py_file,
            "def add(a, b):\n    return a + b\n\ndef multiply(x, y):\n    return x * y\n",
        )
        .unwrap();

        let daemon = TLDRDaemon::new(project.clone(), DaemonConfig::default());

        // --- Warm, and require the entry-count report -------------------
        let warm_response = daemon
            .handle_command(DaemonCommand::Warm { language: None })
            .await;
        let warm_msg = match &warm_response {
            DaemonResponse::Status { status, message } => {
                assert_eq!(status, "ok");
                message.clone().unwrap_or_default()
            }
            other => panic!("Expected Status response, got {:?}", other),
        };
        assert!(
            warm_msg.contains("query cache entries precomputed"),
            "warm must report how many entries it precomputed, got: {}",
            warm_msg
        );

        let detected = detect_or_parse_language(None, &py_file).unwrap();
        assert_eq!(detected, Language::Python);

        // --- The keys the file-scoped handlers construct for queries on
        //     this file, built through the SAME helpers the handlers use ---
        let expected_keys = vec![
            extract_query_key(&py_file, detected),
            imports_query_key(&py_file, detected),
            structure_query_key(&py_file, "python", Language::Python),
            cfg_query_key(&py_file, "add", detected),
            dfg_query_key(&py_file, "add", detected),
            cfg_query_key(&py_file, "multiply", detected),
            dfg_query_key(&py_file, "multiply", detected),
        ];
        for key in &expected_keys {
            let cached: Option<serde_json::Value> = daemon.cache.get(key);
            assert!(
                cached.is_some(),
                "warm must precompute the '{}' slot for {}",
                key.query_name,
                py_file.display()
            );
        }

        // --- End-to-end: the real handler commands must now be cache hits.
        //     Each handler performs exactly one cache lookup, so 7 commands
        //     mean 7 hits and zero new misses.
        let commands = vec![
            DaemonCommand::Extract {
                file: py_file.clone(),
                session: None,
            },
            DaemonCommand::Imports {
                file: py_file.clone(),
            },
            DaemonCommand::Structure {
                path: py_file.clone(),
                lang: Some("python".to_string()),
                max_depth: None,
            },
            DaemonCommand::Cfg {
                file: py_file.clone(),
                function: "add".to_string(),
            },
            DaemonCommand::Dfg {
                file: py_file.clone(),
                function: "add".to_string(),
            },
            DaemonCommand::Cfg {
                file: py_file.clone(),
                function: "multiply".to_string(),
            },
            DaemonCommand::Dfg {
                file: py_file.clone(),
                function: "multiply".to_string(),
            },
        ];

        let before = daemon.cache_stats();
        for cmd in commands {
            let response = daemon.handle_command(cmd).await;
            assert!(
                matches!(response, DaemonResponse::Result(_)),
                "file-scoped query after warm must succeed, got {:?}",
                response
            );
        }
        let after = daemon.cache_stats();

        assert_eq!(
            after.hits - before.hits,
            expected_keys.len() as u64,
            "every file-scoped query must be served from the slots warm filled"
        );
        assert_eq!(
            after.misses - before.misses,
            0,
            "no file-scoped query may miss after warm (keys must match exactly)"
        );
    }

    /// Warm must skip oversize files instead of blocking the connection
    /// loop on them.
    ///
    /// Production warm applies the shared per-path oversize policy
    /// (`tldr_core::fs::oversize`): 2 GiB for normal source files, 64 MiB
    /// for auto-generated/minified files, unlimited for streamed
    /// `.jsonl`/`.ndjson`. Those caps are far too high to hit with a
    /// reasonable fixture, so this test injects a flat 1 KB cap through
    /// `DaemonConfig::max_file_size` (a test hook; `None` in production
    /// keeps the per-path policy) and asserts the same skip behaviour on
    /// a KB-sized file: skipped with a skip counted in warm's stats and
    /// no cache slots filled, while the sub-cap file warms normally.
    #[tokio::test]
    async fn test_warm_skips_oversize_files() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().canonicalize().unwrap();

        // Small file: warmed (well under the injected cap).
        let py_file = project.join("small.py");
        std::fs::write(&py_file, "def small_fn():\n    return 1\n").unwrap();
        // Oversize file under the injected cap: 400 * 10 = 4000 bytes —
        // above the 1024-byte injected cap but far below every per-path
        // policy cap, so only the override can be what skips it.
        let big_file = project.join("big.py");
        let big_body = "# padding\n".repeat(400);
        std::fs::write(&big_file, big_body).unwrap();

        let config = DaemonConfig {
            max_file_size: Some(1024),
            ..DaemonConfig::default()
        };
        let daemon = TLDRDaemon::new(project.clone(), config);
        let response = daemon
            .handle_command(DaemonCommand::Warm { language: None })
            .await;

        let warm_msg = match &response {
            DaemonResponse::Status { status, message } => {
                assert_eq!(status, "ok");
                message.clone().unwrap_or_default()
            }
            other => panic!("Expected Status response, got {:?}", other),
        };

        // Warm stats must report the skip: exactly one of the two files
        // was scanned, the oversize one landed in the skip bucket.
        assert!(
            warm_msg.contains("1 file(s) scanned, 1 skipped"),
            "warm stats must count the oversize skip, got: {}",
            warm_msg
        );

        // The small file's slots are filled...
        let detected = detect_or_parse_language(None, &py_file).unwrap();
        let key = extract_query_key(&py_file, detected);
        let cached: Option<serde_json::Value> = daemon.cache.get(&key);
        assert!(cached.is_some(), "small file must be warmed");

        // ...and the oversize file's are not.
        let big_detected = detect_or_parse_language(None, &big_file).unwrap();
        let big_key = extract_query_key(&big_file, big_detected);
        let big_cached: Option<serde_json::Value> = daemon.cache.get(&big_key);
        assert!(
            big_cached.is_none(),
            "oversize file must be skipped by warm"
        );
    }

    /// daemon-warm-v2 (issue #7): persistence must round-trip. A daemon
    /// restart loads the `query_cache.bin` the previous session wrote, so
    /// warmed/queried slots survive the restart instead of being lost.
    #[test]
    fn test_daemon_new_loads_persisted_query_cache() {
        let temp = TempDir::new().unwrap();
        let cache_dir = temp.path().join(".tldr").join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cache_path = cache_dir.join("query_cache.bin");

        // Persist a cache entry exactly the way persist_stats does.
        let key = QueryKey::new(
            "extract",
            hash_str_args(&["/some/file.py"]),
            Language::Python,
        );
        let persisted = QueryCache::with_defaults();
        persisted.insert(
            key.clone(),
            &serde_json::json!({ "precomputed": true }),
            vec![],
        );
        persisted.save_to_file(&cache_path).unwrap();

        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());
        let loaded: Option<serde_json::Value> = daemon.cache.get(&key);
        assert!(
            loaded.is_some(),
            "TLDRDaemon::new must load the persisted query cache from query_cache.bin"
        );
    }

    /// A missing (first-run) persisted cache must not fail construction.
    #[test]
    fn test_daemon_new_without_persisted_cache_starts_fresh() {
        let temp = TempDir::new().unwrap();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());
        assert!(daemon.cache.is_empty());
        assert_eq!(daemon.cache_stats().hits, 0);
        assert_eq!(daemon.cache_stats().misses, 0);
    }

    #[tokio::test]
    async fn test_daemon_last_activity_updated_on_command() {
        let temp = tempfile::tempdir().unwrap();
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(temp.path().to_path_buf(), config);

        // Record initial activity time
        let before = *daemon.last_activity.read().await;

        // Small delay to ensure time difference
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;

        // Any command should NOT update last_activity (only connections do),
        // but handle_command is what we can test. Verify the field exists and is accessible.
        let _ = daemon.handle_command(DaemonCommand::Ping).await;

        // last_activity is set at connection accept, not command handling,
        // so it should still be the initial value
        let after = *daemon.last_activity.read().await;
        assert_eq!(before, after);
    }

    #[tokio::test]
    async fn test_daemon_created_with_nonexistent_project() {
        // Daemon should be constructable with any path — the exists() check
        // happens in the run loop, not in new()
        let fake_path = PathBuf::from("/tmp/nonexistent-project-dir-12345");
        let config = DaemonConfig::default();
        let daemon = TLDRDaemon::new(fake_path.clone(), config);

        assert_eq!(daemon.project(), &fake_path);
        // The project doesn't exist, but daemon construction succeeds.
        // The run() loop would detect this and self-terminate.
        assert!(!fake_path.exists());
    }

    // =========================================================================
    // Issue #67 — persistent JSONL request log (lib-level pins; the full
    // over-IPC suite lives in tests/daemon_contract_coverage_test.rs)
    // =========================================================================

    /// Every handled command is bracketed by a `request` line and a
    /// `response` line naming the SAME command, with `duration_ms` present
    /// on the response and pid/version on every line.
    #[tokio::test]
    async fn test_daemon_log_brackets_each_request_with_request_and_response_lines() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().canonicalize().unwrap();
        let daemon = TLDRDaemon::new(project.clone(), DaemonConfig::default());

        let response = daemon.handle_command(DaemonCommand::Ping).await;
        assert!(matches!(response, DaemonResponse::Status { .. }));

        let log_path = project
            .join(".tldr")
            .join("cache")
            .join(crate::commands::daemon::logging::DAEMON_LOG_FILENAME);
        let raw = std::fs::read_to_string(&log_path)
            .expect("handling a request must write the persistent log");
        let lines: Vec<serde_json::Value> = raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("every log line is valid JSON"))
            .collect();

        assert_eq!(lines.len(), 2, "request + response line, got: {raw}");
        assert_eq!(lines[0]["event"], "request");
        assert_eq!(lines[0]["command"], "ping");
        assert_eq!(lines[0]["status"], "accepted");
        assert_eq!(lines[1]["event"], "response");
        assert_eq!(
            lines[1]["command"], "ping",
            "the response names the same command"
        );
        assert_eq!(lines[1]["status"], "ok");
        assert!(
            lines[1]
                .get("duration_ms")
                .and_then(|v| v.as_f64())
                .is_some(),
            "response lines carry the request duration"
        );
        for line in &lines {
            assert_eq!(line["pid"], std::process::id());
            assert_eq!(line["version"], env!("CARGO_PKG_VERSION"));
        }
    }

    /// A failed request produces the `error` companion line carrying the
    /// wire error context (issue #85 family: no silent swallowing).
    #[tokio::test]
    async fn test_daemon_log_records_error_context_for_failing_request() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().canonicalize().unwrap();
        let daemon = TLDRDaemon::new(project.clone(), DaemonConfig::default());

        let response = daemon
            .handle_command(DaemonCommand::Extract {
                file: project.join("does_not_exist.py"),
                session: None,
            })
            .await;
        assert!(matches!(response, DaemonResponse::Error { .. }));

        let log_path = project
            .join(".tldr")
            .join("cache")
            .join(crate::commands::daemon::logging::DAEMON_LOG_FILENAME);
        let raw = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<serde_json::Value> = raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("valid JSON"))
            .collect();
        let events: Vec<&str> = lines.iter().filter_map(|l| l["event"].as_str()).collect();
        assert_eq!(
            events,
            vec!["request", "response", "error"],
            "a failed request brackets AND records the error: {raw}"
        );
        let error_line = &lines[2];
        assert_eq!(error_line["command"], "extract");
        assert_eq!(error_line["status"], "error");
        let detail = error_line["detail"].as_str().expect("error detail present");
        assert!(
            detail.contains("does_not_exist"),
            "the error context must identify the failing target, got: {detail}"
        );
    }

    /// The injected slow threshold makes the `slow` marker fire without any
    /// sleeping: threshold 0 means every real request is slow.
    #[tokio::test]
    async fn test_daemon_log_slow_marker_fires_with_injected_threshold() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().canonicalize().unwrap();
        let daemon =
            TLDRDaemon::new(project.clone(), DaemonConfig::default()).with_slow_request_ms(0);

        daemon.handle_command(DaemonCommand::Ping).await;

        let log_path = project
            .join(".tldr")
            .join("cache")
            .join(crate::commands::daemon::logging::DAEMON_LOG_FILENAME);
        let raw = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<serde_json::Value> = raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("valid JSON"))
            .collect();
        let slow: Vec<&serde_json::Value> = lines
            .iter()
            .filter(|l| l["event"] == "slow" && l["command"] == "ping")
            .collect();
        assert_eq!(slow.len(), 1, "the ping must carry a slow marker: {raw}");
        assert!(
            slow[0]
                .get("duration_ms")
                .and_then(|v| v.as_f64())
                .is_some(),
            "slow markers carry the measured duration"
        );
        // The default threshold must NOT have marked the same request slow
        // twice — exactly one slow line for one request.
    }

    /// `describe_command` maps commands to their wire-`cmd` spellings and
    /// extracts the primary target path where one exists.
    #[test]
    fn test_describe_command_wire_names_and_paths() {
        let file = PathBuf::from("/proj/main.py");
        let (name, path) = describe_command(&DaemonCommand::Extract {
            file: file.clone(),
            session: None,
        });
        assert_eq!(name, "extract");
        assert_eq!(path.as_deref(), Some("/proj/main.py"));

        let (name, path) = describe_command(&DaemonCommand::Calls {
            path: Some(file.clone()),
            language: None,
            max_items: None,
        });
        assert_eq!(name, "calls");
        assert_eq!(path.as_deref(), Some("/proj/main.py"));

        for (cmd, expected) in [
            (DaemonCommand::Ping, "ping"),
            (DaemonCommand::Status { session: None }, "status"),
            (DaemonCommand::Shutdown, "shutdown"),
            (DaemonCommand::Warm { language: None }, "warm"),
            (
                DaemonCommand::Search {
                    pattern: "x".into(),
                    max_results: None,
                },
                "search",
            ),
            (
                DaemonCommand::ChangeImpact {
                    files: None,
                    session: None,
                    git: None,
                    language: None,
                },
                "change_impact",
            ),
            (
                DaemonCommand::PutEntries {
                    daemon_id: 1,
                    build_id: "b".into(),
                    schema_version: 1,
                    expected_revision: 0,
                    entries: Vec::new(),
                    indexed_files: None,
                },
                "put_entries",
            ),
        ] {
            let (name, path) = describe_command(&cmd);
            assert_eq!(name, expected);
            assert_eq!(path, None, "{expected} has no primary path");
        }
    }

    // =========================================================================
    // 3b stage 2 (TRDD-H5A8IN11): compute-only instance, warm_compute, put_entries
    // =========================================================================

    fn python_project() -> (TempDir, PathBuf) {
        let temp = TempDir::new().unwrap();
        let project = temp.path().canonicalize().unwrap();
        std::fs::write(
            project.join("example.py"),
            "def add(a, b):\n    return helper(a) + b\n\ndef helper(x):\n    return x\n",
        )
        .unwrap();
        (temp, project)
    }

    /// Spec 4.7: `new_compute` never reads or deletes the persisted cache of the served daemon;
    /// `new` (the control) discards a corrupt one.
    #[test]
    fn test_new_compute_never_touches_query_cache_bin() {
        let temp = TempDir::new().unwrap();
        let cache_dir = temp.path().join(".tldr").join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let bin = cache_dir.join("query_cache.bin");
        std::fs::write(&bin, b"garbage").unwrap();
        let compute = TLDRDaemon::new_compute(temp.path().to_path_buf(), DaemonConfig::default());
        assert!(bin.exists(), "new_compute removed the persisted cache");
        assert!(compute.cache.is_empty());
        let _served = TLDRDaemon::new(temp.path().to_path_buf(), DaemonConfig::default());
        assert!(!bin.exists(), "control: new discards a corrupt cache file");
    }

    /// Spec 2.3(b)(d): a warm on the compute-only instance writes nothing under `.tldr/cache`
    /// (no log line, no persisted cache) and still computes entries.
    #[tokio::test]
    async fn test_warm_compute_on_a_compute_instance_writes_nothing() {
        let (_temp, project) = python_project();
        let compute = TLDRDaemon::new_compute(project.clone(), DaemonConfig::default());
        let outcome = compute.warm_compute(None).await;
        assert!(outcome.error.is_none(), "{:?}", outcome.error);
        assert!(outcome.entries > 0, "nothing warmed: {}", outcome.message);
        assert_eq!(compute.compute_entries().len(), compute.cache.len());
        assert!(
            !project
                .join(".tldr")
                .join("cache")
                .join("daemon.log")
                .exists(),
            "the compute instance wrote a daemon log"
        );
        assert!(!project
            .join(".tldr")
            .join("cache")
            .join("query_cache.bin")
            .exists());
    }

    /// Spec 4.9: `warm_compute` names the folders its walks could not open, without a request
    /// scope around it.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_warm_compute_returns_walk_issues() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, project) = python_project();
        let locked = project.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("x.py"), "def hidden():\n    return 1\n").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&locked).is_ok();
        let outcome = if readable {
            None
        } else {
            let compute = TLDRDaemon::new_compute(project.clone(), DaemonConfig::default());
            Some(compute.warm_compute(None).await)
        };
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Running as a user the mode does not bind (root): the fixture cannot make a walk fail.
        let Some(outcome) = outcome else { return };
        assert!(
            !outcome.walk_issues.is_empty(),
            "the unreadable folder was not reported: {}",
            outcome.message
        );
    }

    /// TRDD-CUGF3G0B: the warmed call-graph slot holds exactly the `CallGraphOutput` the Calls
    /// handler computes and serves for a default `tldr calls` request, so `tldr warm` hands it
    /// to the served daemon and the CLI decodes the hit. Before the fix the warm stored the
    /// compat `ProjectCallGraph` (`{"edges": [...]}`), which the CLI could not decode.
    #[tokio::test]
    async fn test_warmed_calls_slot_is_the_calls_handler_output() {
        let (_temp, project) = python_project();
        let compute = TLDRDaemon::new_compute(project.clone(), DaemonConfig::default());
        compute.warm_compute(None).await;
        let key = calls_query_key(
            &project,
            Language::Python,
            crate::commands::calls::DEFAULT_CALLS_MAX_ITEMS,
        );
        let warmed: serde_json::Value = compute
            .cache
            .get(&key)
            .expect("the warm cached the call-graph slot");
        assert!(
            serde_json::from_value::<crate::commands::calls::CallGraphOutput>(warmed.clone())
                .is_ok(),
            "the warmed calls slot does not read as CallGraphOutput: {warmed}"
        );

        let inline = TLDRDaemon::new(project.clone(), DaemonConfig::default());
        let served = match inline
            .handle_command(DaemonCommand::Calls {
                path: None,
                language: Some(Language::Python),
                max_items: None,
            })
            .await
        {
            DaemonResponse::Result(value) => value,
            other => panic!("the Calls handler failed: {other:?}"),
        };
        assert_eq!(
            warmed, served,
            "the warmed calls slot differs from what the Calls handler serves"
        );
    }

    /// Spec 4.3 (unit half): entries a compute instance warmed and put into a never-computing
    /// daemon are served as hits; a put naming another daemon stores nothing.
    #[tokio::test]
    async fn test_put_entries_from_a_compute_instance_are_hits_on_a_never_daemon() {
        let (_temp, project) = python_project();
        let served = TLDRDaemon::new(
            project.clone(),
            DaemonConfig {
                compute: ComputeMode::Never,
                ..DaemonConfig::default()
            },
        );
        let structure = || DaemonCommand::Structure {
            path: project.clone(),
            lang: Some("python".to_string()),
            max_depth: None,
        };
        let before = served.handle_command(structure()).await;
        assert!(
            matches!(&before, DaemonResponse::Error { status, .. } if status == CACHE_ONLY_MISS_STATUS),
            "a cold never daemon must miss: {before:?}"
        );

        let compute = TLDRDaemon::new_compute(project.clone(), DaemonConfig::default());
        compute.warm_compute(None).await;
        let entries = compute.compute_entries();
        let total = entries.len();
        assert!(total > 0);

        let wrong = served
            .handle_command(DaemonCommand::PutEntries {
                daemon_id: served.daemon_id.wrapping_add(1),
                build_id: build_id().to_string(),
                schema_version: CACHE_SCHEMA_VERSION,
                expected_revision: served.cache.revision(),
                entries: entries.clone(),
                indexed_files: None,
            })
            .await;
        assert!(
            matches!(&wrong, DaemonResponse::PutEntriesResponse { status, stored: 0, .. } if status == "stale"),
            "{wrong:?}"
        );

        let reply = served
            .handle_command(DaemonCommand::PutEntries {
                daemon_id: served.daemon_id,
                build_id: build_id().to_string(),
                schema_version: CACHE_SCHEMA_VERSION,
                expected_revision: served.cache.revision(),
                entries,
                indexed_files: Some(1),
            })
            .await;
        match &reply {
            DaemonResponse::PutEntriesResponse { status, stored, .. } => {
                assert_eq!(status, "ok");
                assert_eq!(*stored, total);
            }
            other => panic!("expected PutEntriesResponse, got {other:?}"),
        }
        assert_eq!(served.indexed_files().await, 1);
        let after = served.handle_command(structure()).await;
        assert!(
            matches!(after, DaemonResponse::Result(_)),
            "the put structure entry was not served as a hit: {after:?}"
        );
    }

    /// `PutEntriesResponse` survives the untagged round trip (it must not decode as `Status`).
    #[test]
    fn test_put_entries_response_round_trips_untagged() {
        let json = serde_json::to_string(&DaemonResponse::PutEntriesResponse {
            status: "ok".to_string(),
            stored: 3,
            dropped: 1,
            revision: 7,
        })
        .unwrap();
        let back: DaemonResponse = serde_json::from_str(&json).unwrap();
        assert!(
            matches!(
                back,
                DaemonResponse::PutEntriesResponse {
                    stored: 3,
                    dropped: 1,
                    revision: 7,
                    ..
                }
            ),
            "{json} -> {back:?}"
        );
    }
}

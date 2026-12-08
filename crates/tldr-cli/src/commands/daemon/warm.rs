//! Warm command implementation
//!
//! CLI command: `tldr warm PATH [--background] [--lang LANG]`
//!
//! Pre-builds caches for faster subsequent queries:
//! - Without a daemon: writes the call-graph cache file
//!   (`.tldr/cache/call_graph.json`).
//! - With a daemon (or with `--background`, which starts one when none runs):
//!   3b stage 2 (TRDD-H5A8IN11). The served daemon never computes
//!   (`ComputeMode::Never`), so this command computes the warm itself, inside
//!   its own governor grant, on a compute-only daemon instance
//!   (`TLDRDaemon::new_compute`), and hands the entries to the served daemon
//!   with `put_entries` (see `warm_into_daemon`).
//!
//! # Behavior
//!
//! 1. If `--background`: ensure a daemon is running for the project (start
//!    one detached when none is), then warm it as in 2.
//! 2. Foreground mode with a running daemon: read its `cache_guard`, compute
//!    in this process, send the entries in `put_entries` chunks; exit non-zero
//!    when entries were computed but none was stored, or when the daemon is an
//!    older binary with no `cache_guard`.
//! 3. Foreground mode without a daemon: build the call-graph cache file
//!    synchronously (query caches are NOT warmed in this mode; see the stderr
//!    hint printed in this path)
//!
//! # Output
//!
//! JSON format:
//! ```json
//! {
//!   "status": "ok",
//!   "files": 150,
//!   "edges": 2500,
//!   "languages": ["python", "typescript"],
//!   "cache_path": ".tldr/cache/call_graph.json"
//! }
//! ```

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use clap::Args;
use regex::Regex;
use serde::{Deserialize, Serialize};
use tldr_core::walker::walk_project;

use crate::output::{OutputFormat, OutputWriter};

use super::daemon::{build_id, start_daemon_background, wait_for_daemon, TLDRDaemon};
use super::error::{DaemonError, DaemonResult};
use super::ipc::{check_socket_alive, send_command, MAX_MESSAGE_SIZE};
use super::salsa::{TransferEntry, CACHE_SCHEMA_VERSION};
use super::types::{CacheGuard, DaemonCommand, DaemonConfig, DaemonResponse};

// =============================================================================
// CLI Arguments
// =============================================================================

/// Arguments for the `warm` command.
#[derive(Debug, Clone, Args)]
pub struct WarmArgs {
    /// Project root directory to warm
    #[arg(default_value = ".")]
    pub path: PathBuf,

    /// Start the project daemon (detached) when none is running, then warm it. The warm itself
    /// runs in this process, in its own governor slot, as without the flag (3b stage 2, Q4).
    #[arg(long, short = 'b')]
    pub background: bool,
    // Note: Use global --lang to specify language, or auto-detect if not specified
}

// =============================================================================
// Output Types
// =============================================================================

/// Output structure for successful warm.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmOutput {
    /// Status message
    pub status: String,
    /// Number of files indexed
    pub files: usize,
    /// Number of call graph edges
    pub edges: usize,
    /// Languages detected/analyzed
    pub languages: Vec<String>,
    /// Path to the cache file
    pub cache_path: PathBuf,
}

/// Call graph edge for serialization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallEdge {
    pub from_file: PathBuf,
    pub from_func: String,
    pub to_file: PathBuf,
    pub to_func: String,
}

/// Call graph cache file format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallGraphCache {
    pub edges: Vec<CallEdge>,
    pub languages: Vec<String>,
    pub timestamp: i64,
}

/// Largest serialized size of one `put_entries` chunk (3b stage 2, TRDD-H5A8IN11).
///
/// WHY: one request must stay under `MAX_MESSAGE_SIZE` (64 MiB), and the daemon deserializes a
/// chunk on its runtime and answers within the 30 s read timeout of the client; 8 MiB keeps
/// both far away.
const PUT_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// An entry larger than this cannot travel even alone (the JSON line around it adds bytes):
/// it is skipped and counted.
const PUT_ENTRY_MAX_BYTES: usize = MAX_MESSAGE_SIZE - 1024 * 1024;

/// Query name of the warmed project call-graph slot, which is not handed over (3b stage 2, R1).
///
/// WHY: the Warm step stores the compat `ProjectCallGraph` (`{"edges": [...]}`) under the key
/// of the default `tldr calls` request, while the Calls handler and the CLI read that key as a
/// `CallGraphOutput`, whose `root`, `nodes`, `total_edges` and `shown_edges` it lacks. A served
/// daemon would answer a hit the CLI cannot deserialize, so the client falls back and computes
/// anyway. The slot stays computed inside the warm (its walk still counts), it is just not sent.
const UNSERVABLE_WARM_SLOT: &str = "calls";

/// Message for a daemon that has no `cache_guard` (Q3: an error, never a silent fallback).
const OLDER_DAEMON: &str = "the daemon does not accept warmed entries (older binary): restart it with `tldr daemon stop` then `tldr daemon start`";

/// Split `entries` into chunks of at most [`PUT_CHUNK_BYTES`] serialized bytes. Returns the
/// chunks and the number of entries too large to send ([`PUT_ENTRY_MAX_BYTES`]).
fn chunk_entries(entries: Vec<TransferEntry>) -> (Vec<Vec<TransferEntry>>, usize) {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut current_bytes = 0usize;
    let mut oversize = 0usize;
    for entry in entries {
        let size = serde_json::to_vec(&entry).map_or(usize::MAX, |v| v.len());
        if size > PUT_ENTRY_MAX_BYTES {
            oversize += 1;
            continue;
        }
        if !current.is_empty() && current_bytes + size > PUT_CHUNK_BYTES {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes += size;
        current.push(entry);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    (chunks, oversize)
}

/// A daemon that runs another binary or another cache schema than this front cannot take its
/// entries (3b stage 2, TRDD-H5A8IN11): the input hashes come from `DefaultHasher`, stable only
/// within one build, and the keys may differ across schemas. Checked right after the status
/// read, so the warm fails before any compute, with the restart command.
fn check_guard_build(guard: &CacheGuard) -> Result<(), String> {
    if guard.build_id != build_id() || guard.schema_version != CACHE_SCHEMA_VERSION {
        return Err(format!(
            "the daemon runs another tldr build (daemon {} schema {}, this binary {} schema {}): restart it with `tldr daemon stop` then `tldr daemon start`",
            guard.build_id,
            guard.schema_version,
            build_id(),
            CACHE_SCHEMA_VERSION
        ));
    }
    Ok(())
}

/// Q8 (3b stage 2, TRDD-H5A8IN11): a warm that computed entries of which the daemon stored
/// none failed (every chunk stale, or every send failed), and says so with the counts; `main`
/// prints it on stderr and exits non-zero. Nothing computed is not a failure (an empty project).
fn nothing_stored_error(
    computed: usize,
    stored: usize,
    dropped: usize,
    oversize_skipped: usize,
    stop_reason: Option<&str>,
) -> Option<String> {
    if computed == 0 || stored > 0 {
        return None;
    }
    Some(format!(
        "warm computed {computed} entries but the daemon stored none ({dropped} dropped{}{})",
        if oversize_skipped > 0 {
            format!(", {oversize_skipped} too large")
        } else {
            String::new()
        },
        stop_reason.map_or_else(String::new, |r| format!("; {r}"))
    ))
}

/// Warm the query caches of the served daemon from this process (3b stage 2, TRDD-H5A8IN11).
///
/// WHY: the served daemon never computes (`ComputeMode::Never`), and `tldr warm` is already a
/// governed heavy front job. So the work runs here, inside the grant, and only the results
/// travel:
/// 1. read the `cache_guard` of the daemon (identity + revision); none = an older daemon, an
///    error naming the restart (Q3);
/// 2. compute on a compute-only daemon instance (`TLDRDaemon::new_compute`, which never touches
///    the persisted cache file) for the project path the daemon serves, so the keys are the
///    ones its handlers build; the warm language is the detected project language (Q7); the
///    folders the walks could not open go into this command report;
/// 3. send the entries the compute cache accepted (Q6 reading A) in chunks of at most
///    [`PUT_CHUNK_BYTES`], one `put_entries` at a time, each with the revision read in step 1,
///    and stop at the first `stale` reply or transport error: a Notify moved the revision, so
///    everything computed before it is suspect, not just that chunk;
/// 4. print the counts. Entries computed but none stored is a failure (Q8).
async fn warm_into_daemon(
    project: &Path,
    format: OutputFormat,
    quiet: bool,
    daemon_started: bool,
) -> anyhow::Result<()> {
    let status = send_command(project, &DaemonCommand::Status { session: None })
        .await
        .map_err(|e| anyhow::anyhow!("could not read the daemon status: {e}"))?;
    let (served_project, guard) = match status {
        DaemonResponse::FullStatus {
            project: served,
            cache_guard: Some(guard),
            ..
        } => (served, guard),
        _ => anyhow::bail!(OLDER_DAEMON),
    };
    check_guard_build(&guard).map_err(anyhow::Error::msg)?;

    let compute = TLDRDaemon::new_compute(served_project, DaemonConfig::default());
    let outcome = compute.warm_compute(None).await;
    for issue in &outcome.walk_issues {
        tldr_core::walker::record_walk_issue(issue.clone());
    }
    if let Some(error) = outcome.error {
        anyhow::bail!("warm failed: {error}");
    }
    let indexed_files = compute.indexed_files().await;
    let (entries, unservable): (Vec<TransferEntry>, Vec<TransferEntry>) = compute
        .compute_entries()
        .into_iter()
        .partition(|e| e.key.query_name != UNSERVABLE_WARM_SLOT);
    let (chunks, oversize_skipped) = chunk_entries(entries);
    // Q8 counts what could be sent: after the R1 and the oversize filters.
    let computed: usize = chunks.iter().map(Vec::len).sum();

    let mut stored = 0usize;
    let mut dropped = 0usize;
    let mut stop_reason: Option<String> = None;
    for (sent, chunk) in chunks.into_iter().enumerate() {
        if stop_reason.is_some() {
            dropped += chunk.len();
            continue;
        }
        let len = chunk.len();
        let cmd = DaemonCommand::PutEntries {
            daemon_id: guard.daemon_id,
            // This binary own identity, never the guard echoed back: the daemon compares it
            // with its own, which is the whole point of the check.
            build_id: build_id().to_string(),
            schema_version: CACHE_SCHEMA_VERSION,
            expected_revision: guard.revision,
            entries: chunk,
            indexed_files: Some(indexed_files),
        };
        match send_command(project, &cmd).await {
            Ok(DaemonResponse::PutEntriesResponse {
                status,
                stored: s,
                dropped: d,
                ..
            }) => {
                stored += s;
                dropped += d;
                if status == "stale" {
                    stop_reason = Some(format!(
                        "the daemon refused chunk {} as stale (its project changed or it restarted since the warm started)",
                        sent + 1
                    ));
                }
            }
            Ok(other) => {
                dropped += len;
                stop_reason = Some(format!(
                    "unexpected daemon reply to put_entries: {}",
                    serde_json::to_string(&other).unwrap_or_default()
                ));
            }
            Err(e) => {
                dropped += len;
                stop_reason = Some(format!("put_entries failed: {e}"));
            }
        }
    }

    if let Some(error) = nothing_stored_error(
        computed,
        stored,
        dropped,
        oversize_skipped,
        stop_reason.as_deref(),
    ) {
        anyhow::bail!(error);
    }

    if !quiet {
        match format {
            OutputFormat::Json | OutputFormat::Compact => {
                let output = serde_json::json!({
                    "status": "ok",
                    "message": outcome.message,
                    "entries_warmed": outcome.entries,
                    "entries_computed": computed,
                    "entries_stored": stored,
                    "entries_dropped": dropped,
                    "oversize_skipped": oversize_skipped,
                    "unservable_skipped": unservable.len(),
                    "daemon_started": daemon_started,
                    "stopped": stop_reason,
                });
                println!("{}", crate::output::json_string(format, &output)?);
            }
            OutputFormat::Text | OutputFormat::Sarif | OutputFormat::Dot => {
                if daemon_started {
                    println!("Daemon started for {}", project.display());
                }
                println!("{}; {stored} stored, {dropped} dropped", outcome.message);
                if let Some(reason) = &stop_reason {
                    eprintln!("tldr warm: {reason}");
                }
            }
        }
    }
    Ok(())
}

// =============================================================================
// Implementation
// =============================================================================

impl WarmArgs {
    /// Run the warm command.
    pub fn run(&self, format: OutputFormat, quiet: bool) -> anyhow::Result<()> {
        // Create a new tokio runtime for the async operations
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(self.run_async(format, quiet))
    }

    /// Async implementation of the warm command.
    async fn run_async(&self, format: OutputFormat, quiet: bool) -> anyhow::Result<()> {
        // Resolve project path to absolute
        let project = self.path.canonicalize().unwrap_or_else(|_| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(&self.path)
        });

        if self.background {
            // Run in background
            self.run_background(&project, format, quiet).await
        } else {
            // Check if daemon is running - if so, send command via IPC
            if check_socket_alive(&project).await {
                self.run_via_daemon(&project, format, quiet).await
            } else {
                // Run synchronously in foreground
                self.run_foreground(&project, format, quiet).await
            }
        }
    }

    /// Run warming with `--background` (daemon-backed).
    ///
    /// 3b stage 2 (TRDD-H5A8IN11, Q4): `-b` keeps one meaning, "start the daemon when none is
    /// running for the project". The warm itself is the same as without `-b`
    /// ([`warm_into_daemon`]): it runs in this process, inside its governor grant, and the
    /// command returns after the entries were handed to the daemon.
    async fn run_background(
        &self,
        project: &Path,
        format: OutputFormat,
        quiet: bool,
    ) -> anyhow::Result<()> {
        let daemon_started = if check_socket_alive(project).await {
            false
        } else {
            start_daemon_background(project).await?;
            wait_for_daemon(project, 10)
                .await
                .map_err(|_| anyhow::anyhow!("Daemon failed to start within timeout"))?;
            true
        };
        warm_into_daemon(project, format, quiet, daemon_started).await
    }

    /// Run warming for a running daemon: [`warm_into_daemon`].
    async fn run_via_daemon(
        &self,
        project: &Path,
        format: OutputFormat,
        quiet: bool,
    ) -> anyhow::Result<()> {
        warm_into_daemon(project, format, quiet, false).await
    }

    /// Run warming synchronously in foreground.
    async fn run_foreground(
        &self,
        project: &Path,
        format: OutputFormat,
        quiet: bool,
    ) -> anyhow::Result<()> {
        let writer = OutputWriter::new(format, quiet);

        if !quiet {
            match format {
                OutputFormat::Text | OutputFormat::Sarif | OutputFormat::Dot => {
                    println!("Warming call graph cache...");
                }
                _ => {}
            }
        }

        // Ensure .tldr directory exists
        let tldr_dir = project.join(".tldr");
        fs::create_dir_all(&tldr_dir)?;

        // Ensure .tldrignore exists
        let ignore_path = project.join(".tldrignore");
        if !ignore_path.exists() {
            fs::write(
                &ignore_path,
                "# TLDR ignore file\n\
                 .git/\n\
                 node_modules/\n\
                 __pycache__/\n\
                 target/\n\
                 build/\n\
                 dist/\n\
                 .venv/\n\
                 venv/\n\
                 *.pyc\n\
                 *.pyo\n",
            )?;
        }

        // Auto-detect languages
        let languages = detect_languages(project)?;

        // Build call graph
        let (files, edges) = build_call_graph(project, &languages)?;

        // Write cache file
        let cache_dir = tldr_dir.join("cache");
        fs::create_dir_all(&cache_dir)?;
        let cache_path = cache_dir.join("call_graph.json");

        let cache = CallGraphCache {
            edges: edges.clone(),
            languages: languages.clone(),
            timestamp: chrono::Utc::now().timestamp(),
        };

        fs::write(&cache_path, serde_json::to_string_pretty(&cache)?)?;

        // daemon-warm-v2 (issue #7): be honest about what this command did.
        // Only the call-graph cache file was written; query-result caches are
        // owned by the daemon process and can only be filled by it. Point the
        // user at the command pair that actually precomputes query caches.
        // `progress` goes to stderr and is auto-suppressed under JSON output.
        writer.progress(
            "Query-result warming happens in the daemon: run `tldr daemon start` \
             then `tldr warm` to precompute query caches",
        );

        // Output result
        let output = WarmOutput {
            status: "ok".to_string(),
            files,
            edges: edges.len(),
            languages,
            cache_path: PathBuf::from(".tldr/cache/call_graph.json"),
        };

        // Always output result (quiet only suppresses progress messages)
        match format {
            OutputFormat::Json | OutputFormat::Compact => {
                println!("{}", crate::output::json_string(format, &output)?);
            }
            OutputFormat::Text | OutputFormat::Sarif | OutputFormat::Dot => {
                println!(
                    "Indexed {} files, found {} edges",
                    output.files, output.edges
                );
                println!("Languages: {}", output.languages.join(", "));
                println!("Cache written to: {}", output.cache_path.display());
            }
        }

        Ok(())
    }
}

// =============================================================================
// Helper Functions
// =============================================================================

/// Hardcoded directory names to always skip during warm walks.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "__pycache__",
    "target",
    "build",
    "dist",
    "venv",
    ".venv",
];

/// Load ignore patterns from `.tldrignore` file in the project root.
/// Returns directory stems to skip (e.g., "corpus" from "corpus/").
fn load_tldrignore(project: &Path) -> HashSet<String> {
    let mut patterns = HashSet::new();
    let ignore_path = project.join(".tldrignore");
    if let Ok(content) = fs::read_to_string(&ignore_path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            // Strip trailing slash for directory patterns
            let name = trimmed.trim_end_matches('/');
            if !name.is_empty() {
                patterns.insert(name.to_string());
            }
        }
    }
    patterns
}

/// Check if a path component should be skipped (hidden, hardcoded, or .tldrignore).
fn should_skip_component(component: &str, ignore_patterns: &HashSet<String>) -> bool {
    component.starts_with('.')
        || SKIP_DIRS.contains(&component)
        || ignore_patterns.contains(component)
}

/// Check if any relative component of `path` (below `project` root) should
/// be skipped per `should_skip_component` (hidden, `SKIP_DIRS`, or user
/// `.tldrignore` patterns). Used as a post-walk filter: the shared walker
/// already covers most of `SKIP_DIRS` (node_modules, target, etc.) plus
/// hidden dirs, but `venv`/`.venv` and user patterns must still be checked
/// here to match the historical behavior.
fn path_has_ignored_component(
    path: &Path,
    project: &Path,
    ignore_patterns: &HashSet<String>,
) -> bool {
    let rel = path.strip_prefix(project).unwrap_or(path);
    rel.components().any(|c| {
        c.as_os_str()
            .to_str()
            .map(|s| should_skip_component(s, ignore_patterns))
            .unwrap_or(false)
    })
}

/// Detect languages present in the project.
fn detect_languages(project: &Path) -> anyhow::Result<Vec<String>> {
    let mut languages = HashSet::new();
    let ignore_patterns = load_tldrignore(project);

    // Walk directory looking for language-specific files. The shared
    // walker handles SKIP_DIRS + hidden dirs; we post-filter for
    // `.tldrignore` patterns that aren't covered by the defaults.
    for entry in walk_project(project)
        .filter(|e| !path_has_ignored_component(e.path(), project, &ignore_patterns))
    {
        if entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            if let Some(ext) = entry.path().extension() {
                let ext_str = ext.to_string_lossy().to_lowercase();
                match ext_str.as_str() {
                    "py" => {
                        languages.insert("python".to_string());
                    }
                    "ts" | "tsx" => {
                        languages.insert("typescript".to_string());
                    }
                    "js" | "jsx" => {
                        languages.insert("javascript".to_string());
                    }
                    "rs" => {
                        languages.insert("rust".to_string());
                    }
                    "go" => {
                        languages.insert("go".to_string());
                    }
                    "java" => {
                        languages.insert("java".to_string());
                    }
                    "rb" => {
                        languages.insert("ruby".to_string());
                    }
                    "cpp" | "cc" | "cxx" | "hpp" | "h" => {
                        languages.insert("cpp".to_string());
                    }
                    "c" => {
                        languages.insert("c".to_string());
                    }
                    _ => {}
                }
            }
        }
    }

    let mut result: Vec<_> = languages.into_iter().collect();
    result.sort();

    if result.is_empty() {
        result.push("unknown".to_string());
    }

    Ok(result)
}

/// Build call graph for the project.
///
/// Returns (file_count, edges).
fn build_call_graph(
    project: &Path,
    languages: &[String],
) -> anyhow::Result<(usize, Vec<CallEdge>)> {
    let mut file_count = 0;
    let mut edges = Vec::new();

    // Get language extensions to filter
    let extensions: HashSet<&str> = languages
        .iter()
        .flat_map(|lang| match lang.as_str() {
            "python" => vec!["py"],
            "typescript" => vec!["ts", "tsx"],
            "javascript" => vec!["js", "jsx"],
            "rust" => vec!["rs"],
            "go" => vec!["go"],
            "java" => vec!["java"],
            "ruby" => vec!["rb"],
            "cpp" => vec!["cpp", "cc", "cxx", "hpp", "h"],
            "c" => vec!["c", "h"],
            _ => vec![],
        })
        .collect();

    // Walk project and extract function definitions and calls. The
    // shared walker handles SKIP_DIRS + hidden dirs; we post-filter
    // for user-defined `.tldrignore` patterns.
    let ignore_patterns = load_tldrignore(project);
    for entry in walk_project(project)
        .filter(|e| !path_has_ignored_component(e.path(), project, &ignore_patterns))
    {
        if entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            let path = entry.path();
            if let Some(ext) = path.extension() {
                let ext_str = ext.to_string_lossy().to_lowercase();
                if extensions.contains(ext_str.as_str()) {
                    file_count += 1;

                    // Extract call edges from this file
                    if let Ok(content) = fs::read_to_string(path) {
                        let file_edges = extract_call_edges(path, &content, &ext_str);
                        edges.extend(file_edges);
                    }
                }
            }
        }
    }

    Ok((file_count, edges))
}

/// Extract call edges from a source file.
///
/// This is a simplified regex-based implementation.
/// Production code would use tree-sitter for accurate parsing.
fn extract_call_edges(file_path: &std::path::Path, content: &str, lang: &str) -> Vec<CallEdge> {
    let mut edges = Vec::new();
    let mut current_func: Option<String> = None;

    // Simple function/method detection patterns
    let func_pattern = match lang {
        "py" => Regex::new(r"^\s*def\s+(\w+)\s*\(").ok(),
        "ts" | "tsx" | "js" | "jsx" => {
            Regex::new(r"(?:function\s+(\w+)|(\w+)\s*(?::\s*\w+)?\s*=\s*(?:async\s+)?(?:function|\([^)]*\)\s*=>))").ok()
        }
        "rs" => Regex::new(r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)").ok(),
        "go" => Regex::new(r"^\s*func\s+(?:\([^)]+\)\s+)?(\w+)\s*\(").ok(),
        "java" => Regex::new(r"^\s*(?:public|private|protected)?\s*(?:static)?\s*\w+\s+(\w+)\s*\(").ok(),
        "rb" => Regex::new(r"^\s*def\s+(\w+)").ok(),
        _ => None,
    };

    // Simple call detection pattern (function calls)
    let call_pattern = Regex::new(r"\b(\w+)\s*\(").ok();

    for line in content.lines() {
        // Check for function definition
        if let Some(ref pattern) = func_pattern {
            if let Some(caps) = pattern.captures(line) {
                // Get the first non-None capture group
                current_func = caps
                    .iter()
                    .skip(1)
                    .flatten()
                    .next()
                    .map(|m| m.as_str().to_string());
            }
        }

        // Check for function calls within current function
        if let (Some(ref current), Some(ref pattern)) = (&current_func, &call_pattern) {
            for caps in pattern.captures_iter(line) {
                if let Some(call) = caps.get(1) {
                    let call_name = call.as_str();
                    // Skip common keywords and builtins
                    if !is_builtin_or_keyword(call_name) && call_name != current {
                        edges.push(CallEdge {
                            from_file: file_path.to_path_buf(),
                            from_func: current.clone(),
                            to_file: file_path.to_path_buf(), // Simplified: assume same file
                            to_func: call_name.to_string(),
                        });
                    }
                }
            }
        }
    }

    edges
}

/// Check if a name is a builtin or language keyword.
fn is_builtin_or_keyword(name: &str) -> bool {
    let common_builtins = [
        "if",
        "else",
        "for",
        "while",
        "return",
        "print",
        "len",
        "str",
        "int",
        "float",
        "bool",
        "list",
        "dict",
        "set",
        "tuple",
        "range",
        "enumerate",
        "zip",
        "map",
        "filter",
        "sorted",
        "reversed",
        "sum",
        "min",
        "max",
        "abs",
        "round",
        "type",
        "isinstance",
        "issubclass",
        "hasattr",
        "getattr",
        "setattr",
        "delattr",
        "open",
        "close",
        "read",
        "write",
        "append",
        "extend",
        "insert",
        "remove",
        "pop",
        "clear",
        "copy",
        "update",
        "get",
        "keys",
        "values",
        "items",
        "join",
        "split",
        "strip",
        "replace",
        "format",
        "console",
        "log",
        "require",
        "import",
        "export",
        "const",
        "let",
        "var",
        "new",
        "this",
        "self",
        "super",
        "class",
        "struct",
        "impl",
        "trait",
        "pub",
        "fn",
        "async",
        "await",
        "match",
        "Some",
        "None",
        "Ok",
        "Err",
        "Vec",
        "String",
        "Box",
        "Arc",
        "Rc",
        "Mutex",
        "Result",
        "Option",
    ];

    common_builtins.contains(&name)
}

/// Public function to run warm command (for daemon integration).
pub async fn cmd_warm(args: WarmArgs) -> DaemonResult<WarmOutput> {
    // Resolve project path
    let project = args.path.canonicalize().unwrap_or_else(|_| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(&args.path)
    });

    // Auto-detect languages
    let languages = detect_languages(&project)
        .map_err(|e| DaemonError::Io(std::io::Error::other(e.to_string())))?;

    // Build call graph
    let (files, edges) = build_call_graph(&project, &languages)
        .map_err(|e| DaemonError::Io(std::io::Error::other(e.to_string())))?;

    // Write cache file
    let cache_dir = project.join(".tldr/cache");
    fs::create_dir_all(&cache_dir).map_err(DaemonError::Io)?;
    let cache_path = cache_dir.join("call_graph.json");

    let cache = CallGraphCache {
        edges: edges.clone(),
        languages: languages.clone(),
        timestamp: chrono::Utc::now().timestamp(),
    };

    fs::write(&cache_path, serde_json::to_string_pretty(&cache)?)?;

    Ok(WarmOutput {
        status: "ok".to_string(),
        files,
        edges: edges.len(),
        languages,
        cache_path: PathBuf::from(".tldr/cache/call_graph.json"),
    })
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    // Q8 (3b stage 2): computed > 0 and stored == 0 is an error with the counts; a partial store
    // or an empty warm is not.
    #[test]
    fn test_nothing_stored_error_only_when_entries_were_computed_and_none_stored() {
        let err = nothing_stored_error(5, 0, 5, 1, Some("the daemon refused chunk 1 as stale"))
            .expect("all dropped must be an error");
        assert!(err.contains("computed 5"), "{err}");
        assert!(err.contains("5 dropped, 1 too large"), "{err}");
        assert!(err.contains("stale"), "{err}");
        assert_eq!(nothing_stored_error(5, 2, 3, 0, None), None);
        assert_eq!(nothing_stored_error(0, 0, 0, 0, None), None);
    }

    // 3b stage 2 (TRDD-H5A8IN11): the front refuses a daemon of another build or cache schema
    // before any compute. Every integration test runs one binary on both sides, so only this
    // test covers the mismatch.
    #[test]
    fn test_check_guard_build_refuses_another_build_or_schema() {
        let same = CacheGuard {
            daemon_id: 1,
            build_id: build_id().to_string(),
            schema_version: CACHE_SCHEMA_VERSION,
            revision: 0,
            entries: 0,
        };
        assert!(check_guard_build(&same).is_ok());
        let other_build = CacheGuard {
            build_id: "0.0.0+schema0+exe1-2".to_string(),
            ..same.clone()
        };
        let err = check_guard_build(&other_build).unwrap_err();
        assert!(err.contains("tldr daemon stop"), "{err}");
        let other_schema = CacheGuard {
            schema_version: CACHE_SCHEMA_VERSION + 1,
            ..same
        };
        assert!(check_guard_build(&other_schema).is_err());
    }

    #[test]
    fn test_warm_args_default() {
        let args = WarmArgs {
            path: PathBuf::from("."),
            background: false,
        };

        assert_eq!(args.path, PathBuf::from("."));
        assert!(!args.background);
    }

    #[test]
    fn test_warm_args_with_options() {
        let args = WarmArgs {
            path: PathBuf::from("/test/project"),
            background: true,
        };

        assert!(args.background);
    }

    #[test]
    fn test_warm_output_serialization() {
        let output = WarmOutput {
            status: "ok".to_string(),
            files: 150,
            edges: 2500,
            languages: vec!["python".to_string(), "typescript".to_string()],
            cache_path: PathBuf::from(".tldr/cache/call_graph.json"),
        };

        let json = serde_json::to_string(&output).unwrap();
        assert!(json.contains("ok"));
        assert!(json.contains("150"));
        assert!(json.contains("2500"));
        assert!(json.contains("python"));
    }

    #[test]
    fn test_detect_languages() {
        let temp = TempDir::new().unwrap();
        fs::write(temp.path().join("main.py"), "def main(): pass").unwrap();
        fs::write(temp.path().join("app.ts"), "function main() {}").unwrap();

        let languages = detect_languages(temp.path()).unwrap();
        assert!(languages.contains(&"python".to_string()));
        assert!(languages.contains(&"typescript".to_string()));
    }

    #[test]
    fn test_detect_languages_empty() {
        let temp = TempDir::new().unwrap();
        let languages = detect_languages(temp.path()).unwrap();
        assert_eq!(languages, vec!["unknown".to_string()]);
    }

    #[test]
    fn test_build_call_graph_python() {
        let temp = TempDir::new().unwrap();
        fs::write(
            temp.path().join("main.py"),
            "def main():\n    helper()\n\ndef helper():\n    pass",
        )
        .unwrap();

        let (files, edges) = build_call_graph(temp.path(), &["python".to_string()]).unwrap();

        assert_eq!(files, 1);
        assert!(!edges.is_empty());
        // Should have edge from main -> helper
        assert!(edges
            .iter()
            .any(|e| e.from_func == "main" && e.to_func == "helper"));
    }

    #[test]
    fn test_extract_call_edges_python() {
        let content = "def foo():\n    bar()\n    baz(1, 2)\n";
        let edges = extract_call_edges(std::path::Path::new("test.py"), content, "py");

        assert!(edges
            .iter()
            .any(|e| e.from_func == "foo" && e.to_func == "bar"));
        assert!(edges
            .iter()
            .any(|e| e.from_func == "foo" && e.to_func == "baz"));
    }

    #[test]
    fn test_is_builtin_or_keyword() {
        assert!(is_builtin_or_keyword("print"));
        assert!(is_builtin_or_keyword("len"));
        assert!(is_builtin_or_keyword("if"));
        assert!(!is_builtin_or_keyword("my_function"));
    }

    #[test]
    fn test_call_graph_cache_serialization() {
        let cache = CallGraphCache {
            edges: vec![CallEdge {
                from_file: PathBuf::from("main.py"),
                from_func: "main".to_string(),
                to_file: PathBuf::from("utils.py"),
                to_func: "helper".to_string(),
            }],
            languages: vec!["python".to_string()],
            timestamp: 1234567890,
        };

        let json = serde_json::to_string(&cache).unwrap();
        assert!(json.contains("main.py"));
        assert!(json.contains("helper"));
        assert!(json.contains("1234567890"));
    }

    // =========================================================================
    // Property-based tests (proptest)
    // =========================================================================

    mod proptest_warm {
        use super::*;
        use proptest::prelude::*;

        /// Generate a valid directory component name (no /, no NUL).
        fn arb_component() -> impl Strategy<Value = String> {
            prop::string::string_regex("[a-zA-Z0-9_.][a-zA-Z0-9_.-]{0,15}").unwrap()
        }

        proptest! {
            /// Invariant: should_skip_component never panics on arbitrary input.
            #[test]
            fn skip_component_no_panic(component in ".*") {
                let patterns = HashSet::new();
                let _ = should_skip_component(&component, &patterns);
            }

            /// Invariant: hidden dirs (starting with .) are always skipped.
            #[test]
            fn hidden_dirs_always_skipped(name in "\\.[a-zA-Z0-9_]{1,20}") {
                let patterns = HashSet::new();
                prop_assert!(should_skip_component(&name, &patterns),
                    "'{}' starts with '.' but was not skipped", name);
            }

            /// Invariant: patterns in ignore set are always skipped.
            #[test]
            fn ignore_patterns_always_skipped(
                name in arb_component(),
                extra in prop::collection::hash_set(arb_component(), 0..5),
            ) {
                let mut patterns = extra;
                patterns.insert(name.clone());
                prop_assert!(should_skip_component(&name, &patterns),
                    "'{}' is in ignore set but was not skipped", name);
            }

            /// Invariant: detect_languages never panics on a temp dir with
            /// arbitrary file names.
            #[test]
            fn detect_languages_no_panic(
                files in prop::collection::vec(
                    (arb_component(), prop::sample::select(vec!["py", "ts", "rs", "go", "rb", "txt", ""])),
                    0..10
                )
            ) {
                let temp = TempDir::new().unwrap();
                for (name, ext) in &files {
                    let filename = if ext.is_empty() {
                        name.clone()
                    } else {
                        format!("{}.{}", name, ext)
                    };
                    let _ = fs::write(temp.path().join(&filename), "content");
                }
                let result = detect_languages(temp.path());
                prop_assert!(result.is_ok(), "detect_languages should not fail");
                let langs = result.unwrap();
                prop_assert!(!langs.is_empty(), "should return at least 'unknown'");
            }
        }
    }
}

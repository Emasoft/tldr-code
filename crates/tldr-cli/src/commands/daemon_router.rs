//! Daemon Router - Auto-route CLI commands through daemon cache
//!
//! This module provides transparent routing of CLI commands through the daemon
//! when it's running, falling back to direct compute when the daemon is unavailable.
//!
//! # Design
//!
//! Each command can call `try_daemon_route()` before doing direct compute.
//! If the daemon is running and responds successfully, the cached result is returned.
//! Otherwise, the command falls back to computing the result directly.
//!
//! # Fallback observability (issue #67)
//!
//! Every `return None` after the IPC attempt appends a `fallback` line to
//! the project's persistent daemon log (`<project>/.tldr/cache/daemon.log`)
//! through the shared [`crate::commands::daemon::logging`] helper — the
//! daemon-to-local fallback is never silent. The helper is best-effort and
//! never creates the log file itself: projects that never ran a daemon gain
//! no new state from a plain direct-compute command.
//!
//! # Performance
//!
//! The daemon maintains Salsa-style query memoization, providing ~35x speedup
//! on cache hits compared to direct computation.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::de::DeserializeOwned;

use crate::commands::daemon::error::DaemonError;
use crate::commands::daemon::ipc::send_raw_command;
use crate::commands::daemon::logging::log_client_fallback;
use crate::commands::daemon::types::CACHE_ONLY_MISS_STATUS;

// =============================================================================
// Governor: routing from inside a grant (governor-router-cache-only-v1)
// =============================================================================

/// Set by `main` when this process runs inside a governor grant (TRDD-H5A8IN11). A router call
/// then never makes the daemon compute: see [`try_daemon_route_with`].
static IN_GRANT: AtomicBool = AtomicBool::new(false);

/// Mark this process as running inside (or outside) a governor grant.
pub fn set_in_grant(in_grant: bool) {
    IN_GRANT.store(in_grant, Ordering::Relaxed);
}

/// Projects whose daemon already answered the capability probe in this process:
/// `(canonical project, declares cache_only)`. One probe per project per process. Never evicted:
/// a CLI process is short-lived; a long-lived embedder whose daemon restarts into another binary
/// would keep the old answer.
static CACHE_ONLY_PROBES: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

/// Does the daemon of `project` declare `cache_only` support in its status reply?
///
/// WHY a probe and not a version check: an older daemon deserializes `{"cmd":..}` and ignores
/// the unknown top-level `cache_only` field, so it would compute inline and outside any slot
/// (E14 of the phase 3 proposal). Only an explicit `"cache_only": true` in the status reply
/// proves the daemon honours the flag. A transport error is returned, not cached.
async fn daemon_declares_cache_only(project: &Path) -> Result<bool, DaemonError> {
    if let Some(known) = CACHE_ONLY_PROBES
        .lock()
        .ok()
        .and_then(|probes| probes.iter().find(|(p, _)| p == project).map(|(_, c)| *c))
    {
        return Ok(known);
    }
    let reply = send_raw_command(project, r#"{"cmd":"status"}"#).await?;
    let declares = serde_json::from_str::<serde_json::Value>(&reply)
        .ok()
        .and_then(|v| v.get("cache_only").and_then(|c| c.as_bool()))
        .unwrap_or(false);
    if let Ok(mut probes) = CACHE_ONLY_PROBES.lock() {
        probes.push((project.to_path_buf(), declares));
    }
    Ok(declares)
}

/// Issue #67: every failure of the daemon route is a client-side fallback to direct compute and
/// must not be silent; this writes its `fallback` line.
fn log_ipc_failure(project: &Path, endpoint: &str, error: &DaemonError) {
    match error {
        DaemonError::NotRunning => log_client_fallback(project, endpoint, "daemon not running"),
        DaemonError::ConnectionRefused => {
            log_client_fallback(project, endpoint, "daemon connection refused")
        }
        e => log_client_fallback(project, endpoint, &format!("daemon ipc error: {}", e)),
    }
}

/// Send a `path` / `file` param in its canonical spelling (TRDD-CUGF3G0B).
///
/// WHY: the daemon handlers key their cache on the request path STRING (`structure_query_key`,
/// `extract_query_key`, `calls_query_key` in daemon.rs), and the served daemon and `tldr warm`
/// use the canonical project path (start.rs canonicalizes it). A path typed raw (relative, or
/// through a symlink such as macOS `/var` -> `/private/var`) would hash another key and miss the
/// warmed entry. Canonicalized here with `Path::canonicalize`, as start.rs does for the project.
/// A path that does not exist (or any non-string value, or any other key) is sent unchanged: the
/// daemon then answers it as before.
fn canonical_path_param(key: &str, value: serde_json::Value) -> serde_json::Value {
    if key != "path" && key != "file" {
        return value;
    }
    let canonical = value
        .as_str()
        .and_then(|raw| Path::new(raw).canonicalize().ok());
    match canonical {
        Some(path) => serde_json::json!(path),
        None => value,
    }
}

/// Whether a daemon hit for `file` is the parse a cold run prints (TRDD-FV5W0QNB).
///
/// WHY: [`canonical_path_param`] sends `file` in its canonical spelling, and the daemon detects
/// the language from that string (`detect_or_parse_language(None, ..)` in the `Extract` and
/// `Imports` arms). Through a symlink whose name and target disagree on language
/// (`notes.txt -> real.py`, `noext -> real.py`) the daemon parsed the TARGET while a cold run
/// parses the LINK as typed, so a hit printed another module (or exit 0 where cold exits 11).
/// Both sides detect by extension first and only then sniff the content, which is the same
/// bytes through a link, so equal `Language::from_path` results mean the same language. A path
/// that does not canonicalize is sent unchanged, so it always matches.
pub fn typed_and_canonical_language_match(file: &Path) -> bool {
    match file.canonicalize() {
        Ok(canonical) => {
            tldr_core::Language::from_path(file) == tldr_core::Language::from_path(&canonical)
        }
        Err(_) => true,
    }
}

/// Spell `path`, taken from a daemon cache hit, the way a cold run prints it (TRDD-CUGF3G0B).
///
/// WHY: [`canonical_path_param`] sends the canonical path, so a hit carries paths under
/// `canonical` (the canonical form of `typed`), while a cold run prints them under the path as
/// the user typed it (`/var/...` rather than `/private/var/...` on macOS, `.` rather than the
/// absolute project). A path under `canonical` is moved under `typed`; any other path is
/// returned unchanged.
pub fn respell_hit_path(path: &Path, canonical: &Path, typed: &Path) -> PathBuf {
    match path.strip_prefix(canonical) {
        Ok(rel) if rel.as_os_str().is_empty() => typed.to_path_buf(),
        Ok(rel) => typed.join(rel),
        Err(_) => path.to_path_buf(),
    }
}

/// Spell a `Skipped <path>: <reason>` warning, taken from a daemon cache hit, the way a cold run
/// spells it (TRDD-85SG1M1M).
///
/// WHY: the walk that filled the slot joined the canonical root (`tldr warm` and the served
/// daemon use it), so a skipped file is named under `canonical`; a cold run joins the path as
/// typed (`./bad.py`, `/var/...` rather than `/private/var/...` on macOS). The path is followed by
/// a separator or by the `:` that ends it; any other warning is returned unchanged (a root that is
/// only a string prefix, such as `/a/b` of `/a/bc/x.py`, is not under it).
pub fn respell_skipped_warning(warning: &str, canonical: &Path, typed: &Path) -> String {
    const PREFIX: &str = "Skipped ";
    let canonical_str = canonical.to_string_lossy();
    let after = match warning
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_prefix(canonical_str.as_ref()))
    {
        Some(after) => after,
        None => return warning.to_string(),
    };
    if after.starts_with(":") {
        return format!("{PREFIX}{}{after}", typed.display());
    }
    let tail = match after.strip_prefix(std::path::MAIN_SEPARATOR) {
        Some(tail) => tail,
        None => return warning.to_string(),
    };
    // `typed` plus the separator exactly as `Path::join` writes it (none added after a trailing
    // one), so the result equals `typed.join(<relative path>)` as a cold walk prints it.
    let joined = typed.join("x");
    let joined = joined.to_string_lossy();
    let base = &joined[..joined.len() - 1];
    format!("{PREFIX}{base}{tail}")
}

// =============================================================================
// Core Router Function
// =============================================================================

/// Try to route a command through the daemon.
///
/// Returns `Some(result)` if the daemon is running and responds successfully.
/// Returns `None` if the daemon is not running or an error occurs (caller should fallback).
///
/// # Arguments
///
/// * `project` - Project root directory (used to find the correct daemon)
/// * `endpoint` - Command name (e.g., "calls", "impact", "structure")
/// * `params` - Additional JSON parameters for the command
///
/// # Example
///
/// ```ignore
/// if let Some(result) = try_daemon_route::<CallGraphOutput>(
///     &self.path,
///     "calls",
///     json!({"language": language.to_string()})
/// ) {
///     return writer.write(&result);
/// }
/// // Fallback to direct compute...
/// ```
pub fn try_daemon_route<T: DeserializeOwned>(
    project: &Path,
    endpoint: &str,
    params: serde_json::Value,
) -> Option<T> {
    // Use blocking runtime for sync commands
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(_) => return None,
    };

    runtime.block_on(try_daemon_route_async(project, endpoint, params))
}

/// Async version of try_daemon_route.
///
/// Used internally and can be called directly from async contexts. Reads the process-wide
/// [`IN_GRANT`] flag (see [`set_in_grant`]).
pub async fn try_daemon_route_async<T: DeserializeOwned>(
    project: &Path,
    endpoint: &str,
    params: serde_json::Value,
) -> Option<T> {
    try_daemon_route_with(project, endpoint, params, IN_GRANT.load(Ordering::Relaxed)).await
}

/// [`try_daemon_route_async`] with `in_grant` given by the caller instead of read from the
/// process-wide flag, so tests can exercise both modes without touching shared state.
pub(crate) async fn try_daemon_route_with<T: DeserializeOwned>(
    project: &Path,
    endpoint: &str,
    params: serde_json::Value,
    in_grant: bool,
) -> Option<T> {
    // Resolve project path to absolute
    let project = project.canonicalize().unwrap_or_else(|_| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(project)
    });

    // Build command JSON
    let mut cmd_obj = serde_json::json!({
        "cmd": endpoint.to_lowercase()
    });

    // Merge additional parameters
    if let serde_json::Value::Object(params_obj) = params {
        if let serde_json::Value::Object(ref mut cmd_map) = cmd_obj {
            for (key, value) in params_obj {
                let value = canonical_path_param(&key, value);
                cmd_map.insert(key, value);
            }
        }
    }

    // governor-router-cache-only-v1 (TRDD-H5A8IN11): a process inside a governor grant already
    // holds its slot. If the daemon computed for it, the work would run on the daemon's own
    // unsized runtime, outside every slot (a bypass of the governor). So from inside a grant
    // the router only READS the daemon: it sends `"cache_only": true` and treats status
    // `"miss"` as a fallback to computing here, in this grant. An older daemon ignores the
    // unknown flag and would compute, so the flag is sent only to a daemon that declares
    // `cache_only` in its status reply; any other daemon is not routed to at all.
    if in_grant {
        match daemon_declares_cache_only(&project).await {
            Ok(true) => {
                if let serde_json::Value::Object(ref mut cmd_map) = cmd_obj {
                    cmd_map.insert("cache_only".to_string(), serde_json::Value::Bool(true));
                }
            }
            Ok(false) => {
                log_client_fallback(
                    &project,
                    endpoint,
                    "daemon does not declare cache-only support (older binary): not routing from inside a grant",
                );
                return None;
            }
            Err(e) => {
                log_ipc_failure(&project, endpoint, &e);
                return None;
            }
        }
    }

    let command_json = match serde_json::to_string(&cmd_obj) {
        Ok(json) => json,
        Err(_) => return None,
    };

    // Send to daemon
    //
    // Issue #67: every failure of the daemon route is a CLIENT-side
    // fallback to direct compute, and it must not be silent. Each
    // `return None` below appends a `fallback` line to the project's
    // persistent daemon log (`<project>/.tldr/cache/daemon.log`) through
    // the shared daemon/CLI helper — best-effort, and only when the log
    // already exists (the helper never creates daemon state in projects
    // that never ran a daemon).
    let response = match send_raw_command(&project, &command_json).await {
        Ok(resp) => resp,
        Err(e) => {
            log_ipc_failure(&project, endpoint, &e);
            return None;
        }
    };

    // Parse response - check for error response first
    let mut response_value: serde_json::Value = match serde_json::from_str(&response) {
        Ok(v) => v,
        Err(e) => {
            log_client_fallback(
                &project,
                endpoint,
                &format!("unparseable daemon response: {}", e),
            );
            return None;
        }
    };

    // governor-router-cache-only-v1: the daemon answered a cache_only request without a
    // cached result. That is a miss, not a failure: the caller computes in its own grant.
    if response_value.get("status").and_then(|s| s.as_str()) == Some(CACHE_ONLY_MISS_STATUS) {
        log_client_fallback(&project, endpoint, "daemon cache miss");
        return None;
    }
    // TRDD-3RTDMPCX: folders the daemon could not open while it computed this
    // answer come back beside it. Take them out BEFORE the typed
    // deserialisation below and hand them to this process's own record, so the
    // command names them in its report like a folder it walked itself.
    for issue in crate::commands::daemon::scoped::take_walk_issues(&mut response_value) {
        tldr_core::walker::record_walk_issue(issue);
    }
    // Check if response is an error
    if let Some(status) = response_value.get("status") {
        if status == "error" {
            log_client_fallback(&project, endpoint, "daemon returned an error response");
            return None;
        }
    }

    // If the response has a "result" field, extract it (daemon wraps results)
    let result_value = if response_value.get("result").is_some() {
        response_value
            .get("result")
            .cloned()
            .unwrap_or(response_value)
    } else {
        response_value
    };

    // Deserialize to target type
    match serde_json::from_value(result_value) {
        Ok(v) => Some(v),
        Err(e) => {
            log_client_fallback(
                &project,
                endpoint,
                &format!("daemon response did not deserialize: {}", e),
            );
            None
        }
    }
}

/// Check if the daemon is running for a project.
///
/// This is a lightweight check that doesn't send a command.
pub fn is_daemon_running(project: &Path) -> bool {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(_) => return false,
    };

    runtime.block_on(is_daemon_running_async(project))
}

/// Async version of is_daemon_running.
pub async fn is_daemon_running_async(project: &Path) -> bool {
    use crate::commands::daemon::ipc::check_socket_alive;
    check_socket_alive(project).await
}

// =============================================================================
// Convenience Builders
// =============================================================================

/// Build JSON params with optional path.
pub fn params_with_path(path: Option<&Path>) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if let Some(p) = path {
        obj.insert("path".to_string(), serde_json::json!(p));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with file path.
pub fn params_with_file(file: &Path) -> serde_json::Value {
    serde_json::json!({
        "file": file
    })
}

/// Build JSON params with file path and optional language hint.
///
/// Used by commands (e.g. `imports`) that accept `--lang` and route through the
/// daemon. JSON key is `"language"` to match the daemon handler's
/// `ImportsRequest.language` field (handlers/ast.rs:L164) — there is no
/// `#[serde(rename)]` on that field, so a `"lang"` key would be silently
/// ignored and the bug would still ship.
pub fn params_with_file_lang(file: &Path, lang: Option<&str>) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("file".to_string(), serde_json::json!(file));
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with file and function.
pub fn params_with_file_function(file: &Path, function: &str) -> serde_json::Value {
    serde_json::json!({
        "file": file,
        "function": function
    })
}

/// Build JSON params with file, function, and line.
pub fn params_with_file_function_line(file: &Path, function: &str, line: u32) -> serde_json::Value {
    serde_json::json!({
        "file": file,
        "function": function,
        "line": line
    })
}

/// Build JSON params with function name and optional depth.
///
/// issue-83-daemon-language-v1: `lang` threads the CLI-side detected
/// language into the daemon `Impact` request. The daemon handler used to
/// resolve a missing language to `Language::Python`, silently analyzing
/// non-Python projects as Python; see `resolve_language_from_root`
/// (commands/daemon/daemon.rs). The JSON key is the canonical `"language"`
/// (the `DaemonCommand::Impact` field name; the legacy `"lang"` spelling is
/// still accepted server-side via serde alias, but `"language"` is what the
/// wire contract documents).
pub fn params_with_func_depth(
    func: &str,
    depth: Option<usize>,
    lang: Option<&str>,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("func".to_string(), serde_json::json!(func));
    if let Some(d) = depth {
        obj.insert("depth".to_string(), serde_json::json!(d));
    }
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with module and optional path.
///
/// issue-83-daemon-language-v1: `lang` threads the CLI-side detected
/// language into the daemon `Importers` request (same rationale as
/// [`params_with_func_depth`]). The module string itself reaches the daemon
/// VERBATIM — the doc-target rewrite stays a direct-compute concern.
pub fn params_with_module(
    module: &str,
    path: Option<&Path>,
    lang: Option<&str>,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("module".to_string(), serde_json::json!(module));
    if let Some(p) = path {
        obj.insert("path".to_string(), serde_json::json!(p));
    }
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with pattern and max_results.
pub fn params_with_pattern(pattern: &str, max_results: Option<usize>) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("pattern".to_string(), serde_json::json!(pattern));
    if let Some(m) = max_results {
        obj.insert("max_results".to_string(), serde_json::json!(m));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with entry point and depth.
///
/// issue-83-daemon-language-v1: `lang` threads the CLI-side detected
/// language into the daemon `Context` request (same rationale as
/// [`params_with_func_depth`]).
pub fn params_with_entry_depth(
    entry: &str,
    depth: Option<usize>,
    lang: Option<&str>,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("entry".to_string(), serde_json::json!(entry));
    if let Some(d) = depth {
        obj.insert("depth".to_string(), serde_json::json!(d));
    }
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params with path and lang.
///
/// issue-83-daemon-language-v1: the key was renamed `"lang"` →
/// `"language"`. `"language"` is the canonical field name on BOTH daemon
/// command shapes that consume this builder (`Structure.lang` is
/// `#[serde(rename = "language", alias = "lang")]`; `Calls.language` uses
/// the same spelling), so the emitted params now work against the plain
/// field name everywhere instead of relying on the alias.
pub fn params_with_path_lang(path: &Path, lang: Option<&str>) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("path".to_string(), serde_json::json!(path));
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

/// Build JSON params for the enriched-search daemon command (issue #65).
///
/// `root` is the CANONICALIZED search root — the daemon resolves a relative
/// path against ITS OWN cwd, which is not the CLI's, so the CLI must send an
/// absolute spelling for the daemon to search the same tree the user asked
/// for (and for the cache key to be stable across cwds).
///
/// `mode` is serialized verbatim into `search_mode` (`"bm25"`,
/// `{"regex": ..}`, `{"hybrid": {query, pattern}}`); the daemon reconstructs
/// the exact `SearchMode` from it, so the two sides share one definition.
pub fn params_for_enriched_search(
    root: &Path,
    query: &str,
    lang: Option<&str>,
    top_k: usize,
    include_callgraph: bool,
    mode: &tldr_core::SearchMode,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("root".to_string(), serde_json::json!(root));
    obj.insert("query".to_string(), serde_json::json!(query));
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    obj.insert("top_k".to_string(), serde_json::json!(top_k));
    obj.insert(
        "include_callgraph".to_string(),
        serde_json::Value::Bool(include_callgraph),
    );
    obj.insert(
        "search_mode".to_string(),
        serde_json::to_value(mode).unwrap_or(serde_json::json!("bm25")),
    );
    serde_json::Value::Object(obj)
}

/// Build JSON params for dead code analysis.
///
/// issue-83-daemon-language-v1: `lang` threads the CLI-side detected
/// language into the daemon `Dead` request (same rationale as
/// [`params_with_func_depth`]).
pub fn params_for_dead(
    path: Option<&Path>,
    entry: Option<&[String]>,
    lang: Option<&str>,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if let Some(p) = path {
        obj.insert("path".to_string(), serde_json::json!(p));
    }
    if let Some(e) = entry {
        obj.insert("entry".to_string(), serde_json::json!(e));
    }
    if let Some(l) = lang {
        obj.insert("language".to_string(), serde_json::json!(l));
    }
    serde_json::Value::Object(obj)
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_params_with_path() {
        let params = params_with_path(Some(Path::new("/test/path")));
        assert_eq!(params.get("path").unwrap(), "/test/path");
    }

    #[test]
    fn test_params_with_path_none() {
        let params = params_with_path(None);
        assert!(params.get("path").is_none());
    }

    #[test]
    fn test_params_with_file_function() {
        let params = params_with_file_function(Path::new("/test/file.py"), "my_func");
        assert_eq!(params.get("file").unwrap(), "/test/file.py");
        assert_eq!(params.get("function").unwrap(), "my_func");
    }

    #[test]
    fn test_params_with_file_function_line() {
        let params = params_with_file_function_line(Path::new("/test/file.py"), "my_func", 42);
        assert_eq!(params.get("file").unwrap(), "/test/file.py");
        assert_eq!(params.get("function").unwrap(), "my_func");
        assert_eq!(params.get("line").unwrap(), 42);
    }

    #[test]
    fn test_params_with_func_depth() {
        let params = params_with_func_depth("process_data", Some(5), None);
        assert_eq!(params.get("func").unwrap(), "process_data");
        assert_eq!(params.get("depth").unwrap(), 5);
    }

    /// issue-83-daemon-language-v1: builders that take a language hint must
    /// emit the canonical `"language"` key, and omit it entirely when no
    /// hint exists (so the daemon's auto-detect fallback applies).
    #[test]
    fn test_language_params_emit_canonical_language_key() {
        let params = params_with_func_depth("process_data", Some(5), Some("rust"));
        assert_eq!(params["language"], "rust");
        assert_eq!(params["func"], "process_data");

        let params = params_with_entry_depth("main", Some(3), Some("rust"));
        assert_eq!(params["language"], "rust");
        assert_eq!(params["entry"], "main");

        let params = params_for_dead(Some(Path::new("/proj")), None, Some("rust"));
        assert_eq!(params["language"], "rust");
        assert_eq!(params["path"], "/proj");

        let params = params_with_module("util", Some(Path::new("/proj")), Some("rust"));
        assert_eq!(params["language"], "rust");
        assert_eq!(params["module"], "util");

        let params = params_with_path_lang(Path::new("/proj"), Some("rust"));
        assert_eq!(params["language"], "rust");
        assert_eq!(params["path"], "/proj");
    }

    #[test]
    fn test_language_params_omitted_when_none() {
        let params = params_with_func_depth("process_data", Some(5), None);
        assert!(params.get("language").is_none());

        let params = params_with_entry_depth("main", Some(3), None);
        assert!(params.get("language").is_none());

        let params = params_for_dead(Some(Path::new("/proj")), None, None);
        assert!(params.get("language").is_none());

        let params = params_with_module("util", Some(Path::new("/proj")), None);
        assert!(params.get("language").is_none());

        let params = params_with_path_lang(Path::new("/proj"), None);
        assert!(params.get("language").is_none());
    }

    #[test]
    fn test_params_with_pattern() {
        let params = params_with_pattern("fn main", Some(100));
        assert_eq!(params.get("pattern").unwrap(), "fn main");
        assert_eq!(params.get("max_results").unwrap(), 100);
    }

    #[test]
    fn test_is_daemon_running_no_daemon() {
        let temp = TempDir::new().unwrap();
        assert!(!is_daemon_running(temp.path()));
    }

    #[test]
    fn test_try_daemon_route_no_daemon() {
        let temp = TempDir::new().unwrap();
        let result: Option<serde_json::Value> =
            try_daemon_route(temp.path(), "ping", serde_json::json!({}));
        assert!(result.is_none());
    }

    #[test]
    fn test_params_with_file_lang_includes_language_key() {
        let params = params_with_file_lang(Path::new("/tmp/myscript"), Some("python"));
        assert_eq!(params["language"], "python");
        assert_eq!(params["file"], "/tmp/myscript");
    }

    #[test]
    fn test_params_with_file_lang_omits_language_when_none() {
        let params = params_with_file_lang(Path::new("/tmp/myscript"), None);
        assert!(params.get("language").is_none());
        assert_eq!(params["file"], "/tmp/myscript");
    }

    // governor-router-cache-only-v1 (TRDD-H5A8IN11): the tests below talk to a fake daemon on
    // the project socket and call `try_daemon_route_with` with `in_grant` given, so they never
    // touch the process-wide `IN_GRANT` flag the other tests in this binary share.
    #[cfg(unix)]
    mod from_a_grant {
        use super::*;
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        use std::sync::Arc;

        /// A daemon that answers every `status` request with `status_reply` and every other
        /// request with a cache-only miss, recording each request line it receives.
        struct FakeDaemon {
            stop: Arc<AtomicBool>,
            seen: Arc<Mutex<Vec<String>>>,
            handle: Option<std::thread::JoinHandle<()>>,
        }

        impl FakeDaemon {
            fn start(project: &Path, status_reply: &'static str) -> Self {
                let socket = crate::commands::daemon::ipc::compute_socket_path(project);
                let _ = std::fs::remove_file(&socket);
                let listener = UnixListener::bind(&socket).unwrap();
                listener.set_nonblocking(true).unwrap();
                let stop = Arc::new(AtomicBool::new(false));
                let seen = Arc::new(Mutex::new(Vec::new()));
                let (stop2, seen2) = (stop.clone(), seen.clone());
                let handle = std::thread::spawn(move || {
                    while !stop2.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                stream.set_nonblocking(false).unwrap();
                                let mut line = String::new();
                                BufReader::new(&stream).read_line(&mut line).unwrap();
                                let reply = if line.contains(r#""cmd":"status""#) {
                                    status_reply
                                } else {
                                    r#"{"status":"miss","error":"cache miss"}"#
                                };
                                seen2.lock().unwrap().push(line.trim().to_string());
                                stream.write_all(reply.as_bytes()).unwrap();
                                stream.write_all(b"\n").unwrap();
                            }
                            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                        }
                    }
                    let _ = std::fs::remove_file(&socket);
                });
                FakeDaemon {
                    stop,
                    seen,
                    handle: Some(handle),
                }
            }

            fn requests(&self) -> Vec<String> {
                self.seen.lock().unwrap().clone()
            }
        }

        impl Drop for FakeDaemon {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::Relaxed);
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
            }
        }

        fn route(project: &Path, in_grant: bool) -> Option<serde_json::Value> {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(try_daemon_route_with(
                    project,
                    "structure",
                    serde_json::json!({"path": project}),
                    in_grant,
                ))
        }

        // EXPECTED RED on HEAD (compile: `try_daemon_route_with` does not exist; at runtime the
        // old router sent the request to any daemon). GREEN: only the status probe is sent.
        #[test]
        fn a_daemon_without_cache_only_support_is_not_routed_to_from_a_grant() {
            let temp = TempDir::new().unwrap();
            let project = temp.path().canonicalize().unwrap();
            let daemon = FakeDaemon::start(&project, r#"{"status":"ready","uptime":1.0}"#);
            assert!(route(&project, true).is_none());
            let requests = daemon.requests();
            assert_eq!(requests.len(), 1, "requests: {requests:?}");
            assert!(requests[0].contains(r#""cmd":"status""#), "{requests:?}");
        }

        // A daemon that declares the capability gets the flag; its "miss" is a fallback.
        #[test]
        fn a_declaring_daemon_gets_cache_only_and_a_miss_falls_back() {
            let temp = TempDir::new().unwrap();
            let project = temp.path().canonicalize().unwrap();
            let daemon = FakeDaemon::start(&project, r#"{"status":"ready","cache_only":true}"#);
            assert!(route(&project, true).is_none());
            let requests = daemon.requests();
            assert_eq!(requests.len(), 2, "requests: {requests:?}");
            assert!(requests[1].contains(r#""cmd":"structure""#), "{requests:?}");
            assert!(requests[1].contains(r#""cache_only":true"#), "{requests:?}");
        }

        // Outside a grant nothing changes: no probe, no flag.
        #[test]
        fn outside_a_grant_the_request_has_no_flag_and_no_probe_is_sent() {
            let temp = TempDir::new().unwrap();
            let project = temp.path().canonicalize().unwrap();
            let daemon = FakeDaemon::start(&project, r#"{"status":"ready"}"#);
            let _ = route(&project, false);
            let requests = daemon.requests();
            assert_eq!(requests.len(), 1, "requests: {requests:?}");
            assert!(requests[0].contains(r#""cmd":"structure""#), "{requests:?}");
            assert!(!requests[0].contains("cache_only"), "{requests:?}");
        }

        // TRDD-CUGF3G0B: `path` and `file` travel canonical, so a request that names the project
        // through a symlink (macOS `/var` -> `/private/var`) hashes the same cache key as the
        // canonical project the served daemon was warmed for. A path that does not exist and
        // any other key travel unchanged. EXPECTED RED before the fix: the link spelling is sent.
        #[test]
        fn path_and_file_params_are_sent_canonical() {
            let temp = TempDir::new().unwrap();
            let project = temp.path().canonicalize().unwrap();
            std::fs::write(project.join("m.py"), "x = 1\n").unwrap();
            let links = TempDir::new().unwrap();
            let link = links.path().join("link");
            std::os::unix::fs::symlink(&project, &link).unwrap();
            let daemon = FakeDaemon::start(&project, r#"{"status":"ready"}"#);
            let missing = link.join("missing.py");
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let _ = runtime.block_on(try_daemon_route_with::<serde_json::Value>(
                &link,
                "extract",
                serde_json::json!({"path": link, "file": link.join("m.py"), "module": link}),
                false,
            ));
            let _ = runtime.block_on(try_daemon_route_with::<serde_json::Value>(
                &link,
                "extract",
                serde_json::json!({"file": missing}),
                false,
            ));
            let requests: Vec<serde_json::Value> = daemon
                .requests()
                .iter()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(requests.len(), 2, "requests: {requests:?}");
            assert_eq!(requests[0]["path"], serde_json::json!(project));
            assert_eq!(requests[0]["file"], serde_json::json!(project.join("m.py")));
            assert_eq!(requests[0]["module"], serde_json::json!(link));
            assert_eq!(requests[1]["file"], serde_json::json!(missing));
        }
    }
}

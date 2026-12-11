//! Search tools: search, bm25, semantic
//!
//! These tools provide various search capabilities over codebases.

use crate::protocol::ToolsCallResult;
use serde_json::Value;
use std::collections::HashSet;

use super::{
    get_optional_int, get_optional_string, get_optional_string_array, get_required_string, to_path,
};

/// Handle tldr_search tool call (regex search)
pub fn handle_search(args: Value) -> ToolsCallResult {
    let pattern = match get_required_string(&args, "pattern") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let extensions = get_optional_string_array(&args, "extensions");
    let context_lines = get_optional_int(&args, "context_lines").unwrap_or(0) as usize;
    let max_results = get_optional_int(&args, "max_results").unwrap_or(100) as usize;
    let max_files = get_optional_int(&args, "max_files").unwrap_or(1000) as usize;

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    // Convert extensions to HashSet if provided
    let ext_set: Option<HashSet<String>> = extensions.map(|exts| {
        exts.into_iter()
            .map(|e| {
                if e.starts_with('.') {
                    e
                } else {
                    format!(".{}", e)
                }
            })
            .collect()
    });

    // why (TRDD-90PAM0Z3): `search_with_skips` also returns the skip line of a
    // named file that could not be searched (binary, unreadable), as the CLI
    // `--regex` reports it; `search` dropped it.
    match tldr_core::search::search_with_skips(
        &pattern,
        &path,
        ext_set.as_ref(),
        context_lines,
        max_results,
        max_files,
        None,
    ) {
        Ok((matches, skips)) => {
            let mut report = serde_json::json!({
                "pattern": pattern,
                "total_matches": matches.len(),
                "matches": matches
            });
            add_skip_fields(&mut report, skips);
            match serde_json::to_string_pretty(&report) {
                Ok(json) => ToolsCallResult::text(json),
                Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
            }
        }
        Err(e) => ToolsCallResult::error(format!("Error: {}", e)),
    }
}

/// Handle tldr_bm25 tool call (BM25 keyword search)
pub fn handle_bm25(args: Value) -> ToolsCallResult {
    let query = match get_required_string(&args, "query") {
        Ok(q) => q,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let top_k = get_optional_int(&args, "top_k").unwrap_or(10) as usize;

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    // Auto-detect language from path or use provided
    let language = get_optional_string(&args, "language");
    let lang = if let Some(l) = language {
        match l.parse::<tldr_core::Language>() {
            Ok(lang) => lang,
            Err(e) => return ToolsCallResult::error(e),
        }
    } else {
        // Default to Python for directory searches. A FILE named as the path is
        // indexed whatever its extension (the language only filters the files of
        // a directory), so this default does not decide a named file.
        tldr_core::Language::Python
    };

    // Build BM25 index from project.
    // why (TRDD-90PAM0Z3): `from_project_with_skips` also returns the skip line of
    // a named file that could not be indexed (binary, unreadable), as the CLI
    // reports it; `from_project` dropped it and the answer was a bare empty list.
    let (index, skips) = match tldr_core::Bm25Index::from_project_with_skips(&path, lang) {
        Ok(built) => built,
        Err(e) => return ToolsCallResult::error(format!("Error building index: {}", e)),
    };

    let results = index.search(&query, top_k);

    let mut report = serde_json::json!({
        "query": query,
        "total_results": results.len(),
        "results": results
    });
    add_skip_fields(&mut report, skips);
    match serde_json::to_string_pretty(&report) {
        Ok(json) => ToolsCallResult::text(json),
        Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
    }
}

/// Add the additive skip fields to a search report, only when something was
/// skipped (the CLI report omits them when empty): `warnings` lists one
/// `Skipped <path>: <reason>` line per entry, `files_skipped` is their count.
///
/// why (TRDD-90PAM0Z3): a search that silently drops a named file gives an empty
/// answer with no reason; the skip must be visible. The list is uncapped:
/// a named root yields at most one skip, a directory regex walk one per file
/// whose read failed.
fn add_skip_fields(report: &mut Value, skips: Vec<String>) {
    if skips.is_empty() {
        return;
    }
    // visible-warning-v1 (TRDD-AFBD76TV): a raw-match note is listed in `warnings`, not counted as a skip.
    let skipped = skips
        .iter()
        .filter(|line| !tldr_core::search::text::is_raw_match_note(line))
        .count();
    report["files_skipped"] = serde_json::json!(skipped);
    report["warnings"] = serde_json::json!(skips);
}

/// Handle tldr_semantic tool call (hybrid search with embeddings)
pub fn handle_semantic(args: Value) -> ToolsCallResult {
    let query = match get_required_string(&args, "query") {
        Ok(q) => q,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let top_k = get_optional_int(&args, "top_k").unwrap_or(10) as usize;

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    // Auto-detect language from path or use provided
    let language = get_optional_string(&args, "language");
    let lang = if let Some(l) = language {
        match l.parse::<tldr_core::Language>() {
            Ok(lang) => lang,
            Err(e) => return ToolsCallResult::error(e),
        }
    } else {
        // Default to Python for directory searches. A FILE named as the path is
        // indexed whatever its extension (the language only filters the files of
        // a directory), so this default does not decide a named file.
        tldr_core::Language::Python
    };

    // Hybrid search (falls back to BM25-only if embedding service unavailable)
    // M8: Graceful degradation when embedding service is not available
    match tldr_core::hybrid_search(&query, &path, lang, top_k, 60.0, None) {
        Ok(report) => {
            let mut report = match serde_json::to_value(&report) {
                Ok(v) => v,
                Err(e) => return ToolsCallResult::error(format!("Serialization error: {}", e)),
            };
            // why (TRDD-90PAM0Z3): `hybrid_search` indexes through
            // `Bm25Index::from_project`, which drops the skip line of a named file
            // that could not be indexed (binary, unreadable). For a named file
            // only, build the (one-file) index once more to read that line, as the
            // CLI reports it; a directory root never adds a skip.
            if path.is_file() {
                if let Ok((_, skips)) = tldr_core::Bm25Index::from_project_with_skips(&path, lang) {
                    add_skip_fields(&mut report, skips);
                }
            }
            match serde_json::to_string_pretty(&report) {
                Ok(json) => ToolsCallResult::text(json),
                Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
            }
        }
        Err(e) => ToolsCallResult::error(format!("Error: {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_handle_search_missing_pattern() {
        let result = handle_search(json!({"path": "."}));
        assert!(result.is_error == Some(true));
        assert!(result.content[0].text.contains("Missing required argument"));
    }

    #[test]
    fn test_handle_search_missing_path() {
        let result = handle_search(json!({"pattern": "test"}));
        assert!(result.is_error == Some(true));
    }

    #[test]
    fn test_handle_bm25_path_not_found() {
        let result = handle_bm25(json!({
            "query": "test",
            "path": "/nonexistent/path"
        }));
        assert!(result.is_error == Some(true));
        assert!(result.content[0].text.contains("Path not found"));
    }
}

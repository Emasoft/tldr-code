//! Search handlers: regex search, context
//!
//! These handlers provide text search and LLM context extraction.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use axum::{extract::State, Json};
use serde::Deserialize;

use crate::server::{DaemonResponse, HandlerError};
use crate::state::DaemonState;

use tldr_core::{
    get_relevant_context, search::search_with_skips as regex_search_with_skips, Language,
    RelevantContext, SearchMatch,
};

// =============================================================================
// Search Handler
// =============================================================================

/// Search request parameters
#[derive(Debug, Deserialize)]
pub struct SearchRequest {
    pub pattern: String,
    #[serde(default)]
    pub extensions: Option<Vec<String>>,
    #[serde(default)]
    pub context_lines: Option<usize>,
    #[serde(default = "default_max_results")]
    pub max_results: usize,
    #[serde(default = "default_max_files")]
    pub max_files: usize,
}

fn default_max_results() -> usize {
    100
}

fn default_max_files() -> usize {
    50
}

/// Search response
///
/// `warnings` / `files_skipped` are additive (TRDD-90PAM0Z3): present only when
/// an entry could not be searched, as in the CLI `--regex` report.
#[derive(Debug, serde::Serialize)]
pub struct SearchResponse {
    pub matches: Vec<SearchMatch>,
    pub total_matches: usize,
    pub files_searched: usize,
    /// One `Skipped <path>: <reason>` line per entry the walk could not search
    /// (a named file that is binary or unreadable, a walked file whose read failed).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Number of skipped entries (the length of `warnings`).
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub files_skipped: usize,
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

/// Search handler - regex pattern search across files
pub async fn search(
    State(state): State<Arc<DaemonState>>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<DaemonResponse<SearchResponse>>, HandlerError> {
    state.touch();

    let project = state.project().clone();
    let pattern = request.pattern;
    let context_lines = request.context_lines.unwrap_or(0);
    let max_results = request.max_results;
    let max_files = request.max_files;

    // Convert extensions to HashSet
    let extensions: Option<HashSet<String>> = request.extensions.map(|exts| {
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

    // Run in blocking context (M10)
    //
    // why (TRDD-90PAM0Z3): `search_with_skips` also returns the skip lines the CLI
    // `--regex` reports (a named file that is binary or unreadable, a walked file
    // whose read failed); `search` dropped them, so the answer was a smaller list
    // with no reason.
    let (result, skips) = tokio::task::spawn_blocking(move || {
        regex_search_with_skips(
            &pattern,
            &project,
            extensions.as_ref(),
            context_lines,
            max_results,
            max_files,
            None,
        )
    })
    .await
    .map_err(|e| {
        HandlerError(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            format!("Task join error: {}", e),
        )
    })?
    .map_err(|e| HandlerError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let response = SearchResponse {
        total_matches: result.len(),
        files_searched: result.iter().map(|m| &m.file).collect::<HashSet<_>>().len(),
        matches: result,
        files_skipped: skips
            .iter()
            .filter(|line| !tldr_core::search::text::is_raw_match_note(line))
            .count(),
        warnings: skips,
    };

    Ok(Json(DaemonResponse::ok(response)))
}

// =============================================================================
// Context Handler
// =============================================================================

/// Context request parameters
#[derive(Debug, Deserialize)]
pub struct ContextRequest {
    pub entry: String,
    #[serde(default = "default_depth")]
    pub depth: usize,
    pub language: String,
    #[serde(default)]
    pub include_docstrings: bool,
    /// Optional file path filter to disambiguate common function names
    #[serde(default)]
    pub file: Option<String>,
}

fn default_depth() -> usize {
    2
}

/// Context handler - extracts LLM-ready context from entry point
pub async fn context(
    State(state): State<Arc<DaemonState>>,
    Json(request): Json<ContextRequest>,
) -> Result<Json<DaemonResponse<ContextResponse>>, HandlerError> {
    state.touch();

    let language: Language = request
        .language
        .parse()
        .map_err(|e: String| HandlerError(axum::http::StatusCode::BAD_REQUEST, e))?;

    let project = state.project().clone();
    let entry = request.entry;
    let depth = request.depth;
    let include_docstrings = request.include_docstrings;
    let file_filter: Option<PathBuf> = request.file.map(PathBuf::from);

    // Run in blocking context (M10)
    let result = tokio::task::spawn_blocking(move || {
        get_relevant_context(
            &project,
            &entry,
            depth,
            language,
            include_docstrings,
            file_filter.as_deref(),
        )
    })
    .await
    .map_err(|e| {
        HandlerError(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            format!("Task join error: {}", e),
        )
    })?
    .map_err(|e| HandlerError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let response = ContextResponse {
        entry_point: result.entry_point.clone(),
        depth: result.depth,
        function_count: result.functions.len(),
        context: result,
    };

    Ok(Json(DaemonResponse::ok(response)))
}

/// Context response with additional metadata
#[derive(Debug, serde::Serialize)]
pub struct ContextResponse {
    pub entry_point: String,
    pub depth: usize,
    pub function_count: usize,
    pub context: RelevantContext,
}

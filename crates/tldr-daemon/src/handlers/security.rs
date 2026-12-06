//! Security handlers: secrets, vuln
//!
//! These handlers provide security analysis including secrets scanning
//! and vulnerability detection via taint analysis.

use std::sync::Arc;

use axum::{extract::State, Json};
use serde::Deserialize;

use crate::server::{DaemonResponse, HandlerError};
use crate::state::DaemonState;

use tldr_core::security::vuln::check_taint_input;
use tldr_core::{
    scan_secrets, scan_vulnerabilities, validate_file_path, Language, SecretsReport, Severity,
    VulnReport, VulnType,
};

// =============================================================================
// Secrets Handler
// =============================================================================

/// Secrets request parameters
#[derive(Debug, Deserialize)]
pub struct SecretsRequest {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default = "default_entropy_threshold")]
    pub entropy_threshold: f64,
    #[serde(default)]
    pub include_test: bool,
    #[serde(default)]
    pub severity_filter: Option<String>,
}

fn default_entropy_threshold() -> f64 {
    4.5
}

/// Secrets handler - scans for hardcoded secrets
pub async fn secrets(
    State(state): State<Arc<DaemonState>>,
    Json(request): Json<SecretsRequest>,
) -> Result<Json<DaemonResponse<SecretsReport>>, HandlerError> {
    state.touch();

    let project = state.project().clone();
    // VAL-001 / issue #5: validate caller-supplied path stays inside the
    // project root before any filesystem read. `validate_file_path` resolves
    // the path (absolute or relative) and returns `PathTraversal` if the
    // canonical form escapes `project`.
    let path = if let Some(p) = &request.path {
        validate_file_path(p, Some(&project))
            .map_err(|e| HandlerError(axum::http::StatusCode::BAD_REQUEST, e.to_string()))?
    } else {
        project
    };

    let entropy_threshold = request.entropy_threshold;
    let include_test = request.include_test;

    // Parse severity filter
    let severity_filter: Option<Severity> =
        request
            .severity_filter
            .as_deref()
            .and_then(|s| match s.to_lowercase().as_str() {
                "low" => Some(Severity::Low),
                "medium" => Some(Severity::Medium),
                "high" => Some(Severity::High),
                "critical" => Some(Severity::Critical),
                _ => None,
            });

    // Run in blocking context (M10)
    let result = tokio::task::spawn_blocking(move || {
        scan_secrets(&path, entropy_threshold, include_test, severity_filter)
    })
    .await
    .map_err(|e| {
        HandlerError(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            format!("Task join error: {}", e),
        )
    })?
    .map_err(|e| HandlerError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(DaemonResponse::ok(result)))
}

// =============================================================================
// Vuln Handler
// =============================================================================

/// Vuln request parameters
#[derive(Debug, Deserialize)]
pub struct VulnRequest {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub vuln_type: Option<String>,
}

/// Vuln handler - detects vulnerabilities via taint analysis
///
/// TRDD-0C8BNHQV: a single file the engine cannot analyze (a data format, a
/// language it does not cover, no recognised extension) is a 400, never a clean
/// report. An unknown `language` is a 400 naming it (TRDD-78RN8MQH). The core
/// report carries `files_scanned` (analyzed files only) and, when something was
/// skipped or nothing was analyzed, `files_skipped` and `warnings`.
pub async fn vuln(
    State(state): State<Arc<DaemonState>>,
    Json(request): Json<VulnRequest>,
) -> Result<Json<DaemonResponse<VulnReport>>, HandlerError> {
    state.touch();

    let project = state.project().clone();
    // VAL-001 / issue #5: validate caller-supplied path stays inside the
    // project root before any filesystem read. `validate_file_path` resolves
    // the path (absolute or relative) and returns `PathTraversal` if the
    // canonical form escapes `project`.
    let path = if let Some(p) = &request.path {
        validate_file_path(p, Some(&project))
            .map_err(|e| HandlerError(axum::http::StatusCode::BAD_REQUEST, e.to_string()))?
    } else {
        project
    };

    // Parse optional language: an unknown value is an error, not "no filter".
    let language: Option<Language> = match request.language.as_deref() {
        None => None,
        Some(s) => Some(s.parse::<Language>().map_err(|_| {
            HandlerError(
                axum::http::StatusCode::BAD_REQUEST,
                format!("vuln: unknown language {s:?}"),
            )
        })?),
    };

    check_taint_input("vuln", &path, language)
        .map_err(|msg| HandlerError(axum::http::StatusCode::BAD_REQUEST, msg))?;

    // Parse vuln type filter: an unknown value is an error naming it and
    // listing the valid ones, not "no filter" (TRDD-B5FGPV7M). Matching is
    // case-insensitive and accepts the short aliases.
    let vuln_type: Option<VulnType> = match request.vuln_type.as_deref() {
        None => None,
        Some(s) => Some(match s.to_lowercase().as_str() {
            "sqlinjection" | "sql_injection" | "sql" => VulnType::SqlInjection,
            "xss" => VulnType::Xss,
            "commandinjection" | "command_injection" | "command" => VulnType::CommandInjection,
            "pathtraversal" | "path_traversal" | "path" => VulnType::PathTraversal,
            "ssrf" => VulnType::Ssrf,
            "deserialization" => VulnType::Deserialization,
            _ => {
                return Err(HandlerError(
                    axum::http::StatusCode::BAD_REQUEST,
                    format!(
                        "vuln: unknown vuln_type {s:?}; valid values: sql_injection, xss, \
                         command_injection, path_traversal, ssrf, deserialization"
                    ),
                ))
            }
        }),
    };

    // Run in blocking context (M10)
    let result =
        tokio::task::spawn_blocking(move || scan_vulnerabilities(&path, language, vuln_type))
            .await
            .map_err(|e| {
                HandlerError(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Task join error: {}", e),
                )
            })?
            .map_err(|e| {
                HandlerError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
            })?;

    Ok(Json(DaemonResponse::ok(result)))
}

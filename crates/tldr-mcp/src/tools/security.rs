//! Security tools: secrets, vuln, api_check, secure
//!
//! These tools provide security analysis for codebases.

use crate::protocol::ToolsCallResult;
use serde_json::Value;
use tldr_core::security::vuln::{check_taint_input, NOTHING_SCANNED};

use super::{get_optional_bool, get_optional_string, get_required_string, to_path};

/// Handle tldr_secrets tool call
pub fn handle_secrets(args: Value) -> ToolsCallResult {
    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let entropy_threshold = args
        .get("entropy_threshold")
        .and_then(|v| v.as_f64())
        .unwrap_or(4.5);
    let include_test = get_optional_bool(&args, "include_test").unwrap_or(false);
    let severity_filter = get_optional_string(&args, "severity_filter");

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    let severity = severity_filter.and_then(|s| match s.to_lowercase().as_str() {
        "low" => Some(tldr_core::Severity::Low),
        "medium" => Some(tldr_core::Severity::Medium),
        "high" => Some(tldr_core::Severity::High),
        "critical" => Some(tldr_core::Severity::Critical),
        _ => None,
    });

    match tldr_core::scan_secrets(&path, entropy_threshold, include_test, severity) {
        Ok(report) => match serde_json::to_string_pretty(&report) {
            Ok(json) => ToolsCallResult::text(json),
            Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
        },
        Err(e) => ToolsCallResult::error(format!("Error: {}", e)),
    }
}

/// Parse the optional `language` argument. An unknown value is an error naming
/// it, never silently dropped (TRDD-78RN8MQH).
fn parse_language(tool: &str, args: &Value) -> Result<Option<tldr_core::Language>, String> {
    match get_optional_string(args, "language") {
        None => Ok(None),
        Some(l) => l
            .parse::<tldr_core::Language>()
            .map(Some)
            .map_err(|_| format!("{tool}: unknown language {l:?}")),
    }
}

/// The `vuln_type` values `tldr_vuln` accepts (the schema enum).
const VULN_TYPES: [(&str, tldr_core::VulnType); 6] = [
    ("SqlInjection", tldr_core::VulnType::SqlInjection),
    ("Xss", tldr_core::VulnType::Xss),
    ("CommandInjection", tldr_core::VulnType::CommandInjection),
    ("PathTraversal", tldr_core::VulnType::PathTraversal),
    ("Ssrf", tldr_core::VulnType::Ssrf),
    ("Deserialization", tldr_core::VulnType::Deserialization),
];

/// Parse the optional `vuln_type` argument. An unknown value is an error naming
/// it and listing the valid ones, never silently "no filter" (TRDD-B5FGPV7M).
fn parse_vuln_type(tool: &str, args: &Value) -> Result<Option<tldr_core::VulnType>, String> {
    match get_optional_string(args, "vuln_type") {
        None => Ok(None),
        Some(s) => VULN_TYPES
            .iter()
            .find(|(name, _)| *name == s)
            .map(|(_, t)| Some(*t))
            .ok_or_else(|| {
                let valid: Vec<&str> = VULN_TYPES.iter().map(|(n, _)| *n).collect();
                format!(
                    "{tool}: unknown vuln_type {s:?}; valid values: {}",
                    valid.join(", ")
                )
            }),
    }
}

/// Handle tldr_vuln tool call
pub fn handle_vuln(args: Value) -> ToolsCallResult {
    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    let lang = match parse_language("tldr_vuln", &args) {
        Ok(l) => l,
        Err(e) => return ToolsCallResult::error(e),
    };

    // A single file the engine cannot analyze is an error, never a clean report.
    if let Err(e) = check_taint_input("tldr_vuln", &path, lang) {
        return ToolsCallResult::error(e);
    }

    let vuln_type = match parse_vuln_type("tldr_vuln", &args) {
        Ok(t) => t,
        Err(e) => return ToolsCallResult::error(e),
    };

    // The report carries `files_scanned` (analyzed files only), and, when
    // something was skipped or nothing was analyzed, `files_skipped` and
    // `warnings`.
    match tldr_core::scan_vulnerabilities(&path, lang, vuln_type) {
        Ok(report) => match serde_json::to_string_pretty(&report) {
            Ok(json) => ToolsCallResult::text(json),
            Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
        },
        Err(e) => ToolsCallResult::error(format!("Error: {}", e)),
    }
}

/// Handle tldr_api_check tool call
pub fn handle_api_check(args: Value) -> ToolsCallResult {
    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let lang = match parse_language("tldr_api_check", &args) {
        Ok(l) => l,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    // A single file the engine cannot analyze is an error, never a clean report.
    if let Err(e) = check_taint_input("tldr_api_check", &path, lang) {
        return ToolsCallResult::error(e);
    }

    // API check looks for insecure API usage patterns
    // This is a simplified implementation that leverages the vuln scanner
    match tldr_core::scan_vulnerabilities(&path, lang, None) {
        Ok(report) => {
            // Filter for API-related issues
            let api_findings: Vec<_> = report
                .findings
                .iter()
                .filter(|f| {
                    matches!(
                        f.vuln_type,
                        tldr_core::VulnType::SqlInjection
                            | tldr_core::VulnType::CommandInjection
                            | tldr_core::VulnType::Deserialization
                    )
                })
                .collect();

            let mut value = serde_json::json!({
                "files_scanned": report.files_scanned,
                "api_issues_found": api_findings.len(),
                "findings": api_findings
            });
            // Additive: present only when the scan skipped files or analyzed
            // nothing.
            if report.files_skipped > 0 {
                value["files_skipped"] = serde_json::json!(report.files_skipped);
            }
            if !report.warnings.is_empty() {
                value["warnings"] = serde_json::json!(report.warnings);
            }
            match serde_json::to_string_pretty(&value) {
                Ok(json) => ToolsCallResult::text(json),
                Err(e) => ToolsCallResult::error(format!("Serialization error: {}", e)),
            }
        }
        Err(e) => ToolsCallResult::error(format!("Error: {}", e)),
    }
}

/// The `tldr_secure` `security_score`. "incomplete" whenever a half did not run
/// to the end: the secrets scan failed, or the taint scan analyzed nothing (even
/// with issues found, the picture is partial), or either half skipped files and
/// found no issue (so "excellent" would read as a clean full scan). `skipped` is
/// the files skipped by both halves together.
fn overall_score(
    total_issues: usize,
    secrets_ok: bool,
    vuln_analyzed: bool,
    skipped: usize,
) -> &'static str {
    if !secrets_ok || !vuln_analyzed || (total_issues == 0 && skipped > 0) {
        "incomplete"
    } else if total_issues == 0 {
        "excellent"
    } else if total_issues < 3 {
        "good"
    } else if total_issues < 10 {
        "fair"
    } else {
        "needs_attention"
    }
}

/// The warning for a failed secrets scan, `None` when it ran.
fn secrets_failure_warning<T, E: std::fmt::Display>(result: &Result<T, E>) -> Option<String> {
    result
        .as_ref()
        .err()
        .map(|e| format!("secrets scan did not run: {e}"))
}

/// Handle tldr_secure tool call (composite security summary)
pub fn handle_secure(args: Value) -> ToolsCallResult {
    let path = match get_required_string(&args, "path") {
        Ok(p) => p,
        Err(e) => return ToolsCallResult::error(e),
    };

    let lang = match parse_language("tldr_secure", &args) {
        Ok(l) => l,
        Err(e) => return ToolsCallResult::error(e),
    };

    let path = to_path(&path);
    if !path.exists() {
        return ToolsCallResult::error(format!("Path not found: {}", path.display()));
    }

    // Combine secrets and vulnerability scanning
    let secrets_result = tldr_core::scan_secrets(&path, 4.5, false, None);
    // The secrets scan works on any text file, but the taint scan does not:
    // a single file it cannot analyze must not read as a clean taint scan
    // (TRDD-0C8BNHQV). What the scan skipped, or that it analyzed nothing,
    // comes back in the report's `warnings` (TRDD-78RN8MQH).
    let mut warnings: Vec<String> = Vec::new();
    let vuln_result = match check_taint_input("tldr_secure", &path, lang) {
        Ok(()) => tldr_core::scan_vulnerabilities(&path, lang, None).map_err(|e| e.to_string()),
        Err(msg) => Err(msg),
    };
    let vuln_analyzed = vuln_result.as_ref().is_ok_and(|r| r.files_scanned > 0);
    let vuln_skipped = vuln_result.as_ref().map_or(0, |r| r.files_skipped);
    match &vuln_result {
        Ok(report) => warnings.extend(report.warnings.iter().cloned()),
        Err(msg) => warnings.push(format!("{NOTHING_SCANNED} by the taint analysis: {msg}")),
    }
    // A failed secrets scan is named too, never silent.
    warnings.extend(secrets_failure_warning(&secrets_result));

    // What the secrets scan could not read is named too (TRDD-9LWUVMOU).
    let secrets_skipped = secrets_result.as_ref().map_or(0, |r| r.files_skipped);
    if let Ok(report) = &secrets_result {
        warnings.extend(report.warnings.iter().cloned());
    }
    // Both halves word an unreadable folder the same way: name it once.
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));

    let secrets_summary = match &secrets_result {
        Ok(report) => {
            let mut summary = serde_json::json!({
                "total_findings": report.findings.len(),
                "files_scanned": report.files_scanned,
                "critical": report.findings.iter().filter(|f| f.severity == tldr_core::Severity::Critical).count(),
                "high": report.findings.iter().filter(|f| f.severity == tldr_core::Severity::High).count(),
                "medium": report.findings.iter().filter(|f| f.severity == tldr_core::Severity::Medium).count(),
                "low": report.findings.iter().filter(|f| f.severity == tldr_core::Severity::Low).count(),
            });
            if report.files_skipped > 0 {
                summary["files_skipped"] = serde_json::json!(report.files_skipped);
            }
            summary
        }
        Err(e) => serde_json::json!({"error": e.to_string()}),
    };

    let vuln_summary = match &vuln_result {
        Ok(report) => {
            let mut summary = serde_json::json!({
                "total_findings": report.findings.len(),
                "files_scanned": report.files_scanned,
                "by_type": report.summary.by_type,
                "affected_files": report.summary.affected_files,
            });
            if report.files_skipped > 0 {
                summary["files_skipped"] = serde_json::json!(report.files_skipped);
            }
            summary
        }
        Err(e) => serde_json::json!({"error": e}),
    };

    // Calculate overall security score
    let secrets_issues = secrets_result
        .as_ref()
        .map(|r| r.findings.len())
        .unwrap_or(0);
    let vuln_issues = vuln_result.as_ref().map(|r| r.findings.len()).unwrap_or(0);
    let total_issues = secrets_issues + vuln_issues;

    let security_score = overall_score(
        total_issues,
        secrets_result.is_ok(),
        vuln_analyzed,
        vuln_skipped + secrets_skipped,
    );

    let mut value = serde_json::json!({
        "security_score": security_score,
        "total_issues": total_issues,
        "secrets": secrets_summary,
        "vulnerabilities": vuln_summary
    });
    if !warnings.is_empty() {
        value["warnings"] = serde_json::json!(warnings);
    }
    ToolsCallResult::text(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_handle_secrets_missing_path() {
        let result = handle_secrets(json!({}));
        assert!(result.is_error == Some(true));
    }

    #[test]
    fn test_handle_secrets_path_not_found() {
        let result = handle_secrets(json!({"path": "/nonexistent/path"}));
        assert!(result.is_error == Some(true));
        assert!(result.content[0].text.contains("Path not found"));
    }

    #[test]
    fn test_handle_vuln_missing_path() {
        let result = handle_vuln(json!({}));
        assert!(result.is_error == Some(true));
    }

    #[test]
    fn test_handle_api_check_missing_path() {
        let result = handle_api_check(json!({}));
        assert!(result.is_error == Some(true));
    }

    /// A failed secrets scan makes the score "incomplete", whatever else it
    /// found (`scan_secrets` never errors on real input today, so the helper is
    /// tested directly); the other tiers are unchanged.
    #[test]
    fn test_overall_score() {
        assert_eq!(overall_score(0, false, true, 0), "incomplete");
        assert_eq!(overall_score(5, false, true, 0), "incomplete");
        assert_eq!(overall_score(5, true, false, 0), "incomplete");
        assert_eq!(overall_score(0, true, true, 2), "incomplete");
        assert_eq!(overall_score(0, true, true, 0), "excellent");
        assert_eq!(overall_score(2, true, true, 1), "good");
        assert_eq!(overall_score(9, true, true, 0), "fair");
        assert_eq!(overall_score(10, true, true, 0), "needs_attention");
    }

    /// The failed-secrets warning names the error; a scan that ran adds none.
    #[test]
    fn test_secrets_failure_warning() {
        let failed: Result<(), String> = Err("disk on fire".to_string());
        let warning = secrets_failure_warning(&failed).expect("a failure is named");
        assert!(warning.contains("disk on fire"), "{warning}");
        assert!(warning.contains("secrets scan did not run"), "{warning}");
        let ok: Result<(), String> = Ok(());
        assert!(secrets_failure_warning(&ok).is_none());
    }
}

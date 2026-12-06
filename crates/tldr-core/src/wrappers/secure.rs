//! Secure wrapper: Security analysis orchestrator
//!
//! Wires existing security analyzers (secrets, vulnerabilities) into a unified report.
//!
//! # Example
//! ```rust,ignore
//! use tldr_core::wrappers::secure::run_secure;
//!
//! let report = run_secure("src/", Some("python"), false)?;
//! for finding in &report.findings {
//!     println!("[{}] {}: {}", finding.severity, finding.category, finding.description);
//! }
//! ```

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::security::vuln::{check_taint_input, NOTHING_SCANNED};
use crate::security::{scan_secrets, scan_vulnerabilities, SecretsReport, VulnReport};
use crate::types::Language;
use crate::wrappers::{progress, safe_call, SubAnalysisResult};
use crate::TldrResult;

// =============================================================================
// Types
// =============================================================================

/// Severity order for sorting (lower = more severe)
const SEVERITY_ORDER: &[(&str, u8)] = &[
    ("critical", 0),
    ("high", 1),
    ("medium", 2),
    ("low", 3),
    ("info", 4),
];

fn severity_rank(severity: &str) -> u8 {
    SEVERITY_ORDER
        .iter()
        .find(|(s, _)| *s == severity.to_lowercase())
        .map(|(_, rank)| *rank)
        .unwrap_or(99)
}

/// A single security finding (unified across secrets and vulnerabilities)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecureFinding {
    /// Category of finding: "secrets" or "vulnerability"
    pub category: String,
    /// Severity level: critical, high, medium, low, info
    pub severity: String,
    /// Description of the finding
    pub description: String,
    /// File path containing the finding
    pub file: String,
    /// Line number
    pub line: usize,
}

/// Complete security analysis report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecureReport {
    /// Wrapper identifier
    pub wrapper: String,
    /// Path analyzed
    pub path: String,
    /// All security findings (sorted by severity)
    pub findings: Vec<SecureFinding>,
    /// Sub-analysis results (secrets, vulnerabilities)
    pub sub_results: HashMap<String, SubAnalysisResult>,
    /// Summary statistics
    pub summary: HashMap<String, serde_json::Value>,
    /// Total elapsed time in milliseconds
    pub total_elapsed_ms: f64,
    /// What a sub-analysis skipped or could not do (an unknown language, a
    /// vulnerability scan that analyzed nothing or skipped files, one that
    /// failed). Absent from JSON when empty. A report with a warning is not a
    /// clean full scan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// =============================================================================
// Main API
// =============================================================================

/// Run security analyses on path.
///
/// # Arguments
/// * `path` - File or directory to analyze
/// * `lang` - Optional language filter: a language name ("python") or an
///   extension ("py"). An unknown value is reported in `warnings` and the
///   vulnerability scan is not run (it used to be dropped silently).
/// * `quick` - If true, skip expensive analyses
///
/// # Returns
/// * `Ok(SecureReport)` - Complete security report. The vulnerability half never
///   reads as a clean scan when it was not: a single file taint analysis cannot
///   handle, a folder with nothing it covers, skipped files and an unknown
///   language all appear in `warnings`, and `summary` carries
///   `vulnerabilities_files_scanned` / `vulnerabilities_files_skipped`. The
///   secrets half is the same: files it could not read (unreadable file or
///   folder, non-UTF-8 text) appear in `warnings` and in `secrets_files_scanned`
///   / `secrets_files_skipped` (binary files are skipped silently).
/// * `Err(TldrError)` - On critical failure
///
/// # Example
/// ```rust,ignore
/// let report = run_secure("src/", Some("python"), false)?;
/// println!("Found {} security issues", report.findings.len());
/// ```
pub fn run_secure(path: &str, lang: Option<&str>, quick: bool) -> TldrResult<SecureReport> {
    let start = Instant::now();
    let mut report = SecureReport {
        wrapper: "secure".to_string(),
        path: path.to_string(),
        findings: Vec::new(),
        sub_results: HashMap::new(),
        summary: HashMap::new(),
        total_elapsed_ms: 0.0,
        warnings: Vec::new(),
    };

    let target_path = Path::new(path);
    // Quick mode currently runs the same two checks as full mode.
    let _ = quick;
    let total_steps = 2; // Currently just secrets + vulns

    // --- Step 1: Secrets scanning ---
    progress(1, total_steps, "secrets");
    let secrets_result = safe_call("secrets", || {
        scan_secrets(target_path, 4.5, false, None).map_err(|e| anyhow::anyhow!("{}", e))
    });
    report
        .sub_results
        .insert("secrets".to_string(), secrets_result);

    // --- Step 2: Vulnerability scanning ---
    progress(2, total_steps, "vulnerabilities");
    // A language name ("python") or an extension ("py"); anything else is an
    // error, not "no filter".
    let language: Result<Option<Language>, String> = match lang {
        None => Ok(None),
        Some(l) => l
            .parse::<Language>()
            .ok()
            .or_else(|| Language::from_extension(&format!(".{}", l)))
            .map(Some)
            .ok_or_else(|| format!("unknown language {l:?}")),
    };
    let vuln_result = safe_call("vulnerabilities", || {
        let language = language.clone().map_err(|e| anyhow::anyhow!("{}", e))?;
        // The secrets scan works on any text file; the taint scan does not.
        check_taint_input("secure", target_path, language).map_err(|e| anyhow::anyhow!("{}", e))?;
        scan_vulnerabilities(target_path, language, None).map_err(|e| anyhow::anyhow!("{}", e))
    });
    report
        .sub_results
        .insert("vulnerabilities".to_string(), vuln_result);

    // Extract findings from sub-results
    report.findings = extract_findings(&report);
    report.warnings = collect_warnings(&report);

    // Sort findings by severity (critical first)
    report.findings.sort_by_key(|a| severity_rank(&a.severity));

    // Build summary
    report.summary = build_summary(&report);

    report.total_elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(report)
}

// =============================================================================
// Internal Implementation
// =============================================================================

/// Extract SecureFinding objects from sub-analysis results
fn extract_findings(report: &SecureReport) -> Vec<SecureFinding> {
    let mut findings = Vec::new();

    // Extract from secrets results
    if let Some(secrets_result) = report.sub_results.get("secrets") {
        if secrets_result.success {
            if let Some(data) = &secrets_result.data {
                if let Ok(secrets_report) = serde_json::from_value::<SecretsReport>(data.clone()) {
                    for secret in secrets_report.findings {
                        findings.push(SecureFinding {
                            category: "secrets".to_string(),
                            severity: format!("{:?}", secret.severity).to_lowercase(),
                            description: secret.description,
                            file: secret.file.to_string_lossy().to_string(),
                            line: secret.line as usize,
                        });
                    }
                }
            }
        }
    }

    // Extract from vulnerability results
    if let Some(vuln_result) = report.sub_results.get("vulnerabilities") {
        if vuln_result.success {
            if let Some(data) = &vuln_result.data {
                if let Ok(vuln_report) = serde_json::from_value::<VulnReport>(data.clone()) {
                    for vuln in vuln_report.findings {
                        findings.push(SecureFinding {
                            category: "vulnerability".to_string(),
                            severity: vuln.severity.to_lowercase(),
                            description: format!("{}: {}", vuln.vuln_type, vuln.remediation),
                            file: vuln.file.to_string_lossy().to_string(),
                            line: vuln.sink.line as usize,
                        });
                    }
                }
            }
        }
    }

    findings
}

/// Warnings of the report: why the secrets half failed, and why the vulnerability
/// half failed or what it skipped or could not analyze. A half that failed, or a
/// vulnerability scan that analyzed nothing, must not read as a clean one.
pub(super) fn collect_warnings(report: &SecureReport) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(secrets_result) = report.sub_results.get("secrets") {
        if !secrets_result.success {
            let why = secrets_result.error.as_deref().unwrap_or("it failed");
            warnings.push(format!("secrets scan did not run: {why}"));
        } else if let Some(secrets_report) = secrets_report_of(report) {
            warnings.extend(secrets_report.warnings);
        }
    }
    if let Some(vuln_result) = report.sub_results.get("vulnerabilities") {
        if !vuln_result.success {
            let why = vuln_result.error.as_deref().unwrap_or("it failed");
            warnings.push(format!(
                "{NOTHING_SCANNED} by the vulnerability scan: {why}"
            ));
        } else if let Some(data) = &vuln_result.data {
            if let Ok(vuln_report) = serde_json::from_value::<VulnReport>(data.clone()) {
                warnings.extend(vuln_report.warnings);
            }
        }
    }
    // Both halves word an unreadable folder the same way: name it once.
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    warnings
}

/// The secrets half's report, `None` when it failed.
fn secrets_report_of(report: &SecureReport) -> Option<SecretsReport> {
    report
        .sub_results
        .get("secrets")
        .filter(|r| r.success)
        .and_then(|r| r.data.clone())
        .and_then(|data| serde_json::from_value::<SecretsReport>(data).ok())
}

/// `(files_scanned, files_skipped)` of the vulnerability half; zeros when it
/// failed.
fn vuln_file_counts(report: &SecureReport) -> (usize, usize) {
    report
        .sub_results
        .get("vulnerabilities")
        .filter(|r| r.success)
        .and_then(|r| r.data.clone())
        .and_then(|data| serde_json::from_value::<VulnReport>(data).ok())
        .map_or((0, 0), |v| (v.files_scanned, v.files_skipped))
}

/// Build summary statistics
fn build_summary(report: &SecureReport) -> HashMap<String, serde_json::Value> {
    let mut summary = HashMap::new();

    let total = report.findings.len();
    let secrets_count = report
        .findings
        .iter()
        .filter(|f| f.category == "secrets")
        .count();
    let vuln_count = report
        .findings
        .iter()
        .filter(|f| f.category == "vulnerability")
        .count();
    let critical_count = report
        .findings
        .iter()
        .filter(|f| f.severity == "critical")
        .count();
    let high_count = report
        .findings
        .iter()
        .filter(|f| f.severity == "high")
        .count();

    summary.insert("total_findings".to_string(), serde_json::json!(total));
    summary.insert(
        "secrets_count".to_string(),
        serde_json::json!(secrets_count),
    );
    summary.insert(
        "vulnerabilities_count".to_string(),
        serde_json::json!(vuln_count),
    );
    summary.insert(
        "critical_count".to_string(),
        serde_json::json!(critical_count),
    );
    summary.insert("high_count".to_string(), serde_json::json!(high_count));
    let (vuln_scanned, vuln_skipped) = vuln_file_counts(report);
    summary.insert(
        "vulnerabilities_files_scanned".to_string(),
        serde_json::json!(vuln_scanned),
    );
    summary.insert(
        "vulnerabilities_files_skipped".to_string(),
        serde_json::json!(vuln_skipped),
    );
    let (secrets_scanned, secrets_skipped) =
        secrets_report_of(report).map_or((0, 0), |s| (s.files_scanned, s.files_skipped));
    summary.insert(
        "secrets_files_scanned".to_string(),
        serde_json::json!(secrets_scanned),
    );
    summary.insert(
        "secrets_files_skipped".to_string(),
        serde_json::json!(secrets_skipped),
    );

    summary
}

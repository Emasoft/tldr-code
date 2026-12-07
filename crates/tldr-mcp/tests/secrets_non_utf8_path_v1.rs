//! TRDD-HXF79LMO: a finding whose file name is not UTF-8 must not lose the
//! whole secrets report.
//!
//! `SecretFinding.file` is a `PathBuf`; serde refuses to serialize a `PathBuf`
//! that is not valid UTF-8, so one such finding made `tldr_secrets` answer
//! "Serialization error" instead of the report. The path is now written lossily
//! (invalid bytes become U+FFFD). macOS cannot create such a file name, so the
//! report is built in memory; a Linux-only test drives the real tool.

use std::collections::HashMap;
use std::path::PathBuf;

use tldr_core::security::secrets::{SecretFinding, SecretsReport, SecretsSummary, Severity};

fn finding(file: PathBuf) -> SecretFinding {
    SecretFinding {
        file,
        line: 3,
        column: 0,
        pattern: "Password".to_string(),
        severity: Severity::High,
        masked_value: "********".to_string(),
        description: "Hardcoded password detected".to_string(),
        line_content: None,
    }
}

fn report(findings: Vec<SecretFinding>) -> SecretsReport {
    SecretsReport {
        summary: SecretsSummary {
            total_findings: findings.len(),
            by_severity: HashMap::new(),
            by_pattern: HashMap::new(),
        },
        findings,
        files_scanned: 1,
        patterns_checked: 1,
        files_skipped: 0,
        warnings: Vec::new(),
    }
}

#[cfg(unix)]
fn non_utf8_path() -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(b"/proj/caf\xe9.env"))
}

#[cfg(unix)]
#[test]
fn report_with_a_non_utf8_path_still_serializes() {
    let path = non_utf8_path();
    assert!(path.to_str().is_none(), "fixture must not be UTF-8");
    let report = report(vec![finding(path), finding(PathBuf::from("/proj/ok.env"))]);

    let text = serde_json::to_string(&report).expect("the report must serialize");
    let value: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
    assert_eq!(
        value["findings"][0]["file"], "/proj/caf\u{FFFD}.env",
        "{text}"
    );
    assert_eq!(value["findings"][1]["file"], "/proj/ok.env", "{text}");
    assert_eq!(
        value["findings"].as_array().map(Vec::len),
        Some(2),
        "{text}"
    );

    // The lossy form is still a report the types can read back.
    let back: SecretsReport = serde_json::from_str(&text).expect("lossy output deserializes");
    assert_eq!(back.findings.len(), 2);
    assert_eq!(
        back.findings[0].file,
        PathBuf::from("/proj/caf\u{FFFD}.env")
    );
}

/// A path that is valid UTF-8 (non-ASCII included) serializes exactly as before.
#[test]
fn utf8_path_serializes_unchanged() {
    let report = report(vec![finding(PathBuf::from("/proj/caf\u{e9}/a b.env"))]);
    let value = serde_json::to_value(&report).expect("serializes");
    assert_eq!(value["findings"][0]["file"], "/proj/caf\u{e9}/a b.env");
}

/// Linux only: macOS refuses a non-UTF-8 file name, so this test is compiled out
/// there and a macOS run does not report it as passed. Where it runs, the real
/// tool must answer with the report instead of a serialization error.
#[cfg(target_os = "linux")]
#[test]
fn tool_reports_a_secret_in_a_non_utf8_file_name() {
    use std::os::unix::ffi::OsStrExt;
    use tldr_mcp::tools::security::handle_secrets;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.env");
    let file = tmp.path().join(name);
    let body = format!("DB_PASSWORD={}\n", ["hunter", "22", "xyz"].concat());
    std::fs::write(&file, body).expect("a Linux file system accepts a non-UTF-8 name");
    let result = handle_secrets(serde_json::json!({
        "path": tmp.path().to_str().expect("utf-8 temp dir"),
    }));
    assert_ne!(result.is_error, Some(true), "{}", result.content[0].text);
    let value: serde_json::Value =
        serde_json::from_str(&result.content[0].text).expect("tool output is JSON");
    assert!(
        value["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "{value}"
    );
}

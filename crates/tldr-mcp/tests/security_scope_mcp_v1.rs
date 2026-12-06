//! TRDD-0C8BNHQV: the MCP security tools never read as a clean scan for an
//! input the taint engine cannot analyze (the CLI got this fix in
//! TRDD-W10DSBTZ, commit 6533e88f).
//!
//! `tldr_vuln`, `tldr_api_check` and `tldr_secure` call
//! `tldr_core::scan_vulnerabilities`, which counted every recognised file
//! (JSON, TOML, ...) as scanned although the data formats have no taint
//! patterns, and returns an empty report for a file whose language it cannot
//! tell. The fix is additive: a single file it cannot analyze is an error, and
//! a folder with nothing coverable reports `files_scanned: 0` plus a
//! `warnings` entry.

use std::path::Path;

use serde_json::{json, Value};
use tempfile::TempDir;
use tldr_mcp::protocol::ToolsCallResult;
use tldr_mcp::tools::security::{handle_api_check, handle_secure, handle_vuln};

const PY_VULN: &str = "import os\n\ndef f(x):\n    os.system(input())\n";

fn write(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let file = dir.join(name);
    std::fs::write(&file, body).expect("write fixture");
    file
}

fn text_of(result: &ToolsCallResult) -> &str {
    &result.content[0].text
}

fn report_of(result: &ToolsCallResult) -> Value {
    assert_ne!(
        result.is_error,
        Some(true),
        "tool returned an error: {}",
        text_of(result)
    );
    serde_json::from_str(text_of(result)).expect("tool output is JSON")
}

fn has_nothing_scanned(report: &Value) -> bool {
    report["warnings"].as_array().is_some_and(|w| {
        w.iter().any(|x| {
            x.as_str()
                .is_some_and(|s| s.contains("nothing was scanned"))
        })
    })
}

fn path_arg(p: &Path) -> String {
    p.to_str().expect("utf-8 path").to_string()
}

/// A single file in a language the engine does not cover, or with no
/// recognised extension, is an error for `tldr_vuln` and `tldr_api_check`.
#[test]
fn single_file_the_engine_cannot_analyze_is_an_error() {
    let tmp = TempDir::new().expect("tempdir");
    let json = write(tmp.path(), "x.json", "{\"a\": 1}\n");
    let toml = write(tmp.path(), "x.toml", "[a]\nb = 1\n");
    let make = write(tmp.path(), "Makefile", "all:\n\techo hi\n");

    for (tool, args, needle) in [
        (
            "vuln",
            json!({"path": path_arg(&json)}),
            "does not cover json files",
        ),
        (
            "vuln",
            json!({"path": path_arg(&json), "language": "json"}),
            "does not cover json files",
        ),
        (
            "vuln",
            json!({"path": path_arg(&toml), "language": "python"}),
            "does not cover toml files",
        ),
        (
            "vuln",
            json!({"path": path_arg(&make)}),
            "no recognised source extension",
        ),
        (
            "api_check",
            json!({"path": path_arg(&json)}),
            "does not cover json files",
        ),
        (
            "api_check",
            json!({"path": path_arg(&make)}),
            "no recognised source extension",
        ),
    ] {
        let result = if tool == "vuln" {
            handle_vuln(args.clone())
        } else {
            handle_api_check(args.clone())
        };
        assert_eq!(
            result.is_error,
            Some(true),
            "{tool} {args}: must be an error, got: {}",
            text_of(&result)
        );
        assert!(
            text_of(&result).contains(needle),
            "{tool} {args}: error must contain {needle:?}, got: {}",
            text_of(&result)
        );
    }
}

/// A folder holding only JSON: nothing is scanned, and the output says so.
#[test]
fn folder_without_covered_files_says_nothing_was_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.json", "{\"a\": 1}\n");
    let path = path_arg(tmp.path());

    let vuln = report_of(&handle_vuln(json!({"path": path})));
    assert_eq!(vuln["files_scanned"], 0, "vuln: {vuln}");
    assert!(has_nothing_scanned(&vuln), "vuln: {vuln}");

    let with_lang = report_of(&handle_vuln(json!({"path": path, "language": "json"})));
    assert_eq!(with_lang["files_scanned"], 0, "vuln json: {with_lang}");
    assert!(has_nothing_scanned(&with_lang), "vuln json: {with_lang}");

    let api = report_of(&handle_api_check(json!({"path": path})));
    assert_eq!(api["files_scanned"], 0, "api_check: {api}");
    assert!(has_nothing_scanned(&api), "api_check: {api}");
}

/// A mixed folder counts and scans only its covered files and does not warn.
#[test]
fn mixed_folder_counts_only_covered_files() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.json", "{\"a\": 1}\n");
    write(tmp.path(), "b.py", PY_VULN);
    let path = path_arg(tmp.path());

    let vuln = report_of(&handle_vuln(json!({"path": path})));
    assert_eq!(vuln["files_scanned"], 1, "vuln: {vuln}");
    assert!(
        vuln["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "the Python finding must survive: {vuln}"
    );
    assert!(!has_nothing_scanned(&vuln), "vuln: {vuln}");

    let api = report_of(&handle_api_check(json!({"path": path})));
    assert_eq!(api["files_scanned"], 1, "api_check: {api}");
    assert!(!has_nothing_scanned(&api), "api_check: {api}");
}

/// `tldr_secure` combines secrets and vuln scans. When the vuln half analyzed
/// nothing, the score must not read "excellent" and the output must say why.
#[test]
fn secure_with_nothing_for_the_taint_scan_is_not_excellent() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.json", "{\"a\": 1}\n");
    let json_file = tmp.path().join("a.json");

    for target in [tmp.path(), json_file.as_path()] {
        let report = report_of(&handle_secure(json!({"path": path_arg(target)})));
        assert_ne!(
            report["security_score"], "excellent",
            "{target:?}: nothing was taint-scanned: {report}"
        );
        assert_eq!(
            report["security_score"], "incomplete",
            "{target:?}: {report}"
        );
        assert!(has_nothing_scanned(&report), "{target:?}: {report}");
        assert!(
            report["secrets"].is_object(),
            "secrets half still runs: {report}"
        );
    }
}

/// Control: a folder with a covered, clean file keeps its normal score.
#[test]
fn secure_with_a_clean_covered_file_keeps_its_score() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", "def f(x):\n    return x + 1\n");
    let report = report_of(&handle_secure(json!({"path": path_arg(tmp.path())})));
    assert_eq!(report["security_score"], "excellent", "{report}");
    assert!(!has_nothing_scanned(&report), "{report}");
}

/// TRDD-0C8BNHQV gap 2 on the MCP path: a folder or file whose only covered
/// file is not readable text (here invalid UTF-8) analyzed nothing, so it must
/// not read as clean either.
#[test]
fn binary_only_covered_file_reads_as_nothing_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    let bad = tmp.path().join("bad.py");
    std::fs::write(&bad, b"\x80\x81\x82\x83 not text").expect("write");

    for target in [tmp.path(), bad.as_path()] {
        let path = path_arg(target);
        let vuln = report_of(&handle_vuln(json!({"path": path})));
        assert_eq!(vuln["files_scanned"], 0, "{target:?} vuln: {vuln}");
        assert!(has_nothing_scanned(&vuln), "{target:?} vuln: {vuln}");

        let api = report_of(&handle_api_check(json!({"path": path})));
        assert_eq!(api["files_scanned"], 0, "{target:?} api_check: {api}");
        assert!(has_nothing_scanned(&api), "{target:?} api_check: {api}");

        let secure = report_of(&handle_secure(json!({"path": path})));
        assert_eq!(
            secure["security_score"], "incomplete",
            "{target:?} secure: {secure}"
        );
        assert!(has_nothing_scanned(&secure), "{target:?} secure: {secure}");
    }
}

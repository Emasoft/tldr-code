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
use tldr_mcp::tools::security::{handle_api_check, handle_secrets, handle_secure, handle_vuln};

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
    // Extensionless: its content sniffs to text. An unknown extension is never
    // sniffed.
    let make = write(tmp.path(), "Makefile", "all:\n\techo hi\n");
    let xyz = write(
        tmp.path(),
        "notes.xyz",
        "#!/usr/bin/env python3\nprint(1)\n",
    );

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
            "does not cover text files",
        ),
        (
            "api_check",
            json!({"path": path_arg(&json)}),
            "does not cover json files",
        ),
        (
            "api_check",
            json!({"path": path_arg(&xyz)}),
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

/// TRDD-9LWUVMOU: a file the secrets scan could not read (here text that is not
/// UTF-8) is counted and named by `tldr_secrets`, and `tldr_secure` does not
/// score the folder better than "incomplete" with no issue found.
#[test]
fn secrets_scan_that_skipped_files_says_so() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", "def f(x):\n    return x + 1\n");
    std::fs::write(tmp.path().join("latin1.json"), b"{\"name\": \"caf\xe9\"}\n").expect("write");
    let args = json!({"path": path_arg(tmp.path())});

    let secrets = report_of(&handle_secrets(args.clone()));
    assert_eq!(secrets["files_scanned"], 1, "{secrets}");
    assert_eq!(secrets["files_skipped"], 1, "{secrets}");
    assert!(
        secrets["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("latin1.json")),
        "{secrets}"
    );

    let secure = report_of(&handle_secure(args));
    assert_eq!(secure["secrets"]["files_skipped"], 1, "{secure}");
    assert_eq!(secure["security_score"], "incomplete", "{secure}");
    assert!(
        secure["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.contains("latin1.json")))),
        "{secure}"
    );
}

/// Control: a complete secrets scan carries no skip keys.
#[test]
fn complete_secrets_scan_has_no_skip_keys() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", "def f(x):\n    return x + 1\n");
    let secrets = report_of(&handle_secrets(json!({"path": path_arg(tmp.path())})));
    assert!(secrets.get("files_skipped").is_none(), "{secrets}");
    assert!(secrets.get("warnings").is_none(), "{secrets}");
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

// ---- TRDD-78RN8MQH ----

const NOT_UTF8: &[u8] = b"\x80\x81\x82\x83 not text";

/// An unknown `language` value is an error naming it, never silently ignored.
#[test]
fn invalid_language_is_an_error_naming_the_value() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", PY_VULN);
    let path = path_arg(tmp.path());
    for (tool, result) in [
        (
            "vuln",
            handle_vuln(json!({"path": path, "language": "cobol"})),
        ),
        (
            "api_check",
            handle_api_check(json!({"path": path, "language": "cobol"})),
        ),
        (
            "secure",
            handle_secure(json!({"path": path, "language": "cobol"})),
        ),
    ] {
        assert_eq!(result.is_error, Some(true), "{tool}: {}", text_of(&result));
        assert!(
            text_of(&result).contains("cobol"),
            "{tool}: the error must name the bad value: {}",
            text_of(&result)
        );
    }
    // A valid one still works.
    let ok = report_of(&handle_vuln(json!({"path": path, "language": "python"})));
    assert_eq!(ok["files_scanned"], 1, "{ok}");
}

/// An unknown `vuln_type` is an error naming it and listing the valid values,
/// never silently "no filter" (TRDD-B5FGPV7M).
#[test]
fn invalid_vuln_type_is_an_error_naming_the_value_and_listing_valid_ones() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", PY_VULN);
    let path = path_arg(tmp.path());
    let result = handle_vuln(json!({"path": path, "vuln_type": "SqlInjecton"}));
    assert_eq!(result.is_error, Some(true), "{}", text_of(&result));
    let message = text_of(&result);
    assert!(
        message.contains("SqlInjecton"),
        "the error must name the bad value: {message}"
    );
    for valid in [
        "SqlInjection",
        "Xss",
        "CommandInjection",
        "PathTraversal",
        "Ssrf",
        "Deserialization",
    ] {
        assert!(
            message.contains(valid),
            "the error must list {valid}: {message}"
        );
    }
    // A valid one still filters.
    let ok = report_of(&handle_vuln(
        json!({"path": path, "vuln_type": "CommandInjection"}),
    ));
    assert_eq!(ok["files_scanned"], 1, "{ok}");
    assert!(
        ok["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "the command injection finding survives its own filter: {ok}"
    );
}

/// A scan that skipped a file says so in `files_skipped` + `warnings`, and
/// `tldr_secure` does not call a partly skipped, issue-free scan excellent.
#[test]
fn partly_skipped_scan_reports_the_skip() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", "def f(x):\n    return x + 1\n");
    std::fs::write(tmp.path().join("bad.py"), NOT_UTF8).expect("write");
    let path = path_arg(tmp.path());

    let vuln = report_of(&handle_vuln(json!({"path": path})));
    assert_eq!(vuln["files_scanned"], 1, "vuln: {vuln}");
    assert_eq!(vuln["files_skipped"], 1, "vuln: {vuln}");
    assert!(
        vuln["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.contains("bad.py")))),
        "vuln: {vuln}"
    );

    let api = report_of(&handle_api_check(json!({"path": path})));
    assert_eq!(api["files_skipped"], 1, "api_check: {api}");
    assert!(
        api["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.contains("bad.py")))),
        "api_check: {api}"
    );

    let secure = report_of(&handle_secure(json!({"path": path})));
    assert_eq!(secure["security_score"], "incomplete", "secure: {secure}");
    assert_eq!(
        secure["vulnerabilities"]["files_skipped"], 1,
        "secure: {secure}"
    );
    assert!(
        secure["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.contains("bad.py")))),
        "secure: {secure}"
    );
}

/// `security_score` is "incomplete" whenever the taint half analyzed nothing,
/// also when the secrets half found issues.
#[test]
fn score_is_incomplete_when_the_taint_scan_analyzed_nothing_even_with_issues() {
    let tmp = TempDir::new().expect("tempdir");
    // Synthetic: the access-key prefix and a filler, so no key is stored in the repository.
    let key = format!("AKIA{}", "Q7".repeat(8));
    write(tmp.path(), "cfg.json", &format!("{{\"id\": \"{key}\"}}\n"));
    let report = report_of(&handle_secure(json!({"path": path_arg(tmp.path())})));
    assert!(
        report["total_issues"].as_u64().is_some_and(|n| n > 0),
        "precondition: the secrets half must find the key: {report}"
    );
    assert_eq!(report["security_score"], "incomplete", "{report}");
}

/// An extensionless script with a covered shebang is analyzed.
#[test]
fn shebang_script_is_analyzed() {
    let tmp = TempDir::new().expect("tempdir");
    let script = write(
        tmp.path(),
        "runme",
        &format!("#!/usr/bin/env python3\n{PY_VULN}"),
    );
    for target in [script.as_path(), tmp.path()] {
        let vuln = report_of(&handle_vuln(json!({"path": path_arg(target)})));
        assert_eq!(vuln["files_scanned"], 1, "{target:?}: {vuln}");
        assert!(
            vuln["findings"].as_array().is_some_and(|f| !f.is_empty()),
            "{target:?}: {vuln}"
        );
    }
}

/// A valid `language` argument narrows `tldr_secure` and `tldr_api_check`, as
/// it does `tldr_vuln` (it was parsed and then ignored).
#[test]
fn language_argument_narrows_secure_and_api_check() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.py", "def f(x):\n    return x\n");
    write(
        tmp.path(),
        "b.js",
        "function f(req) { eval(req.query.x); }\n",
    );
    let path = path_arg(tmp.path());

    let all = report_of(&handle_secure(json!({"path": path})));
    assert_eq!(all["vulnerabilities"]["files_scanned"], 2, "{all}");
    let py = report_of(&handle_secure(json!({"path": path, "language": "python"})));
    assert_eq!(py["vulnerabilities"]["files_scanned"], 1, "{py}");

    let all = report_of(&handle_api_check(json!({"path": path})));
    assert_eq!(all["files_scanned"], 2, "{all}");
    let py = report_of(&handle_api_check(
        json!({"path": path, "language": "python"}),
    ));
    assert_eq!(py["files_scanned"], 1, "{py}");
}

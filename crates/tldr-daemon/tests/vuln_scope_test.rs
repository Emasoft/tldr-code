//! TRDD-0C8BNHQV: the tldr-daemon `vuln` handler never reads as a clean scan
//! for an input the taint engine cannot analyze (the CLI got this fix in
//! TRDD-W10DSBTZ, commit 6533e88f).
//!
//! `tldr_core::scan_vulnerabilities` counted every recognised file (JSON, TOML,
//! ...) as scanned although the data formats have no taint patterns, and
//! returns an empty report for a file whose language it cannot tell. The
//! handler now answers 400 for a single file it cannot analyze, and for a
//! folder with nothing coverable it reports `files_scanned: 0` plus a
//! `warnings` entry (additive: absent when empty).
//!
//! Assertions run against the SERIALIZED response, the wire a consumer reads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{extract::State, http::StatusCode, Json};
use serde_json::Value;
use tempfile::TempDir;

use tldr_daemon::handlers::security::{vuln, VulnRequest};
use tldr_daemon::server::compute_socket_path;
use tldr_daemon::state::DaemonState;

const PY_VULN: &str = "import os\n\ndef f(x):\n    os.system(input())\n";

fn make_state(project_root: PathBuf) -> Arc<DaemonState> {
    let socket = compute_socket_path(&project_root, "1.0");
    Arc::new(DaemonState::new(project_root, socket))
}

/// Run `vuln` on `target` with `project` as the served root: the serialized
/// body on success, `(status, message)` on a handler error.
async fn run_vuln(
    project: &Path,
    target: &Path,
    language: Option<&str>,
) -> Result<Value, (StatusCode, String)> {
    let state = make_state(project.to_path_buf());
    let response = vuln(
        State(state),
        Json(VulnRequest {
            path: Some(target.to_str().expect("utf-8 path").to_string()),
            language: language.map(str::to_string),
            vuln_type: None,
        }),
    )
    .await;
    match response {
        Ok(r) => Ok(serde_json::to_value(&r.0).expect("response serializes")),
        Err(e) => Err((e.0, e.1)),
    }
}

fn has_nothing_scanned(report: &Value) -> bool {
    report["warnings"].as_array().is_some_and(|w| {
        w.iter().any(|x| {
            x.as_str()
                .is_some_and(|s| s.contains("nothing was scanned"))
        })
    })
}

#[tokio::test]
async fn single_file_the_engine_cannot_analyze_is_rejected() {
    let tmp = TempDir::new().expect("tempdir");
    let json = tmp.path().join("x.json");
    std::fs::write(&json, "{\"a\": 1}\n").expect("write");
    let toml = tmp.path().join("x.toml");
    std::fs::write(&toml, "[a]\nb = 1\n").expect("write");
    let make = tmp.path().join("Makefile");
    std::fs::write(&make, "all:\n\techo hi\n").expect("write");
    let xyz = tmp.path().join("notes.xyz");
    std::fs::write(&xyz, "#!/usr/bin/env python3\nprint(1)\n").expect("write");

    for (target, language, needle) in [
        (&json, None, "does not cover json files"),
        (&json, Some("json"), "does not cover json files"),
        (&toml, Some("python"), "does not cover toml files"),
        // Extensionless: its content sniffs to text.
        (&make, None, "does not cover text files"),
        // An unknown extension is never sniffed.
        (&xyz, None, "no recognised source extension"),
    ] {
        match run_vuln(tmp.path(), target, language).await {
            Ok(body) => panic!("{target:?} {language:?}: must be rejected, got: {body}"),
            Err((status, message)) => {
                assert_eq!(status, StatusCode::BAD_REQUEST, "{target:?}: {message}");
                assert!(
                    message.contains(needle),
                    "{target:?} {language:?}: message must contain {needle:?}, got: {message}"
                );
            }
        }
    }
}

#[tokio::test]
async fn folder_without_covered_files_says_nothing_was_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("a.json"), "{\"a\": 1}\n").expect("write");

    for language in [None, Some("json")] {
        let body = run_vuln(tmp.path(), tmp.path(), language)
            .await
            .map_err(|e| e.1)
            .expect("a folder is not an error");
        let report = &body["result"];
        assert_eq!(report["files_scanned"], 0, "{language:?}: {body}");
        assert!(has_nothing_scanned(report), "{language:?}: {body}");
    }
}

/// A mixed folder counts only its covered files and carries no warning.
#[tokio::test]
async fn mixed_folder_counts_only_covered_files() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("a.json"), "{\"a\": 1}\n").expect("write");
    std::fs::write(tmp.path().join("b.py"), PY_VULN).expect("write");

    let body = run_vuln(tmp.path(), tmp.path(), None)
        .await
        .map_err(|e| e.1)
        .expect("ok");
    let report = &body["result"];
    assert_eq!(report["files_scanned"], 1, "{body}");
    assert!(
        report["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "the Python finding must survive: {body}"
    );
    assert!(report.get("warnings").is_none(), "no warning: {body}");
}

/// TRDD-0C8BNHQV gap 2 on the daemon path: a covered file that is not readable
/// text (invalid UTF-8) analyzed nothing, so the answer must say so.
#[tokio::test]
async fn binary_only_covered_file_reads_as_nothing_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    let bad = tmp.path().join("bad.py");
    std::fs::write(&bad, b"\x80\x81\x82\x83 not text").expect("write");

    for target in [tmp.path(), bad.as_path()] {
        let body = run_vuln(tmp.path(), target, None)
            .await
            .map_err(|e| e.1)
            .expect("a skipped-only input is not an error");
        let report = &body["result"];
        assert_eq!(report["files_scanned"], 0, "{target:?}: {body}");
        assert!(has_nothing_scanned(report), "{target:?}: {body}");
    }
}

// ---- TRDD-78RN8MQH ----

/// An unknown `language` value is a 400 naming it, never silently ignored.
#[tokio::test]
async fn invalid_language_is_a_400_naming_the_value() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("ok.py"), PY_VULN).expect("write");
    match run_vuln(tmp.path(), tmp.path(), Some("cobol")).await {
        Ok(body) => panic!("must be rejected, got: {body}"),
        Err((status, message)) => {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{message}");
            assert!(message.contains("cobol"), "must name the value: {message}");
        }
    }
    let ok = run_vuln(tmp.path(), tmp.path(), Some("python"))
        .await
        .map_err(|e| e.1)
        .expect("a valid language still works");
    assert_eq!(ok["result"]["files_scanned"], 1, "{ok}");
}

/// An unknown `vuln_type` is a 400 naming it and listing the valid values,
/// never silently "no filter" (TRDD-B5FGPV7M).
#[tokio::test]
async fn invalid_vuln_type_is_a_400_naming_the_value_and_listing_valid_ones() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("ok.py"), PY_VULN).expect("write");
    let state = make_state(tmp.path().to_path_buf());
    let request = |vuln_type: &str| VulnRequest {
        path: Some(tmp.path().to_str().expect("utf-8 path").to_string()),
        language: None,
        vuln_type: Some(vuln_type.to_string()),
    };

    let result = vuln(State(state.clone()), Json(request("sqlinjecton"))).await;
    assert!(result.is_err(), "an unknown vuln_type must be rejected");
    let Err(err) = result else { return };
    assert_eq!(err.0, StatusCode::BAD_REQUEST, "{}", err.1);
    assert!(
        err.1.contains("sqlinjecton"),
        "must name the value: {}",
        err.1
    );
    for valid in [
        "sql_injection",
        "xss",
        "command_injection",
        "path_traversal",
        "ssrf",
        "deserialization",
    ] {
        assert!(err.1.contains(valid), "must list {valid}: {}", err.1);
    }
    // Valid spellings, including an alias, still work.
    for ok in ["command", "command_injection", "CommandInjection"] {
        let response = vuln(State(state.clone()), Json(request(ok)))
            .await
            .ok()
            .expect("a valid vuln_type is accepted");
        let body = serde_json::to_value(&response.0).expect("serializes");
        assert_eq!(body["result"]["files_scanned"], 1, "{ok}: {body}");
    }
}

/// A scan that skipped a file says so in `files_skipped` + `warnings`.
#[tokio::test]
async fn partly_skipped_scan_reports_the_skip() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("ok.py"), PY_VULN).expect("write");
    std::fs::write(tmp.path().join("bad.py"), b"\x80\x81\x82\x83 not text").expect("write");
    let body = run_vuln(tmp.path(), tmp.path(), None)
        .await
        .map_err(|e| e.1)
        .expect("ok");
    let report = &body["result"];
    assert_eq!(report["files_scanned"], 1, "{body}");
    assert_eq!(report["files_skipped"], 1, "{body}");
    assert!(
        report["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.contains("bad.py")))),
        "{body}"
    );
}

/// An extensionless script with a covered shebang is analyzed.
#[tokio::test]
async fn shebang_script_is_analyzed() {
    let tmp = TempDir::new().expect("tempdir");
    let script = tmp.path().join("runme");
    std::fs::write(&script, format!("#!/usr/bin/env python3\n{PY_VULN}")).expect("write");
    for target in [script.as_path(), tmp.path()] {
        let body = run_vuln(tmp.path(), target, None)
            .await
            .map_err(|e| e.1)
            .expect("ok");
        let report = &body["result"];
        assert_eq!(report["files_scanned"], 1, "{target:?}: {body}");
        assert!(
            report["findings"].as_array().is_some_and(|f| !f.is_empty()),
            "{target:?}: {body}"
        );
    }
}

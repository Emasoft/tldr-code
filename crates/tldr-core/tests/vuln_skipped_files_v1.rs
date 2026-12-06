//! TRDD-78RN8MQH: a vuln scan that skipped files says so, and a shebang script
//! in a covered language is scanned.
//!
//! `scan_vulnerabilities` used to print a skipped file (unreadable, not UTF-8)
//! on stderr only, counted a file whose language it could not tell as nothing,
//! and refused extensionless shebang scripts. The report now carries
//! `files_skipped` and `warnings` (additive: absent when there is nothing to
//! say), and `files_scanned` counts only the files actually analyzed.
//!
//! Assertions read the SERIALIZED report, the wire the CLI, MCP and the daemon
//! hand to consumers.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;
use tldr_core::security::vuln::{check_taint_input, scan_vulnerabilities};
use tldr_core::wrappers::secure::run_secure;

const PY_VULN: &str = "import os\n\ndef f(x):\n    os.system(input())\n";
const NOT_UTF8: &[u8] = b"\x80\x81\x82\x83 not text";

fn write(dir: &Path, name: &str, body: &[u8]) -> std::path::PathBuf {
    let file = dir.join(name);
    std::fs::write(&file, body).expect("write fixture");
    file
}

fn scan(path: &Path) -> Value {
    let report = scan_vulnerabilities(path, None, None).expect("scan");
    serde_json::to_value(&report).expect("serializes")
}

fn warnings_of(report: &Value) -> Vec<String> {
    report["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn count(report: &Value, key: &str) -> u64 {
    report[key].as_u64().unwrap_or(0)
}

#[test]
fn skipped_file_beside_an_analyzed_one_is_reported() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", PY_VULN.as_bytes());
    write(tmp.path(), "bad.py", NOT_UTF8);
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    assert!(
        warnings_of(&report).iter().any(|w| w.contains("bad.py")),
        "the skipped file must be named: {report}"
    );
    assert!(
        !warnings_of(&report)
            .iter()
            .any(|w| w.contains("nothing was scanned")),
        "one file was analyzed: {report}"
    );
    assert!(
        report["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "the analyzed file keeps its finding: {report}"
    );
}

#[test]
fn only_skipped_files_read_as_nothing_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "bad.py", NOT_UTF8);
    for target in [tmp.path().to_path_buf(), tmp.path().join("bad.py")] {
        let report = scan(&target);
        assert_eq!(count(&report, "files_scanned"), 0, "{target:?}: {report}");
        assert_eq!(count(&report, "files_skipped"), 1, "{target:?}: {report}");
        assert!(
            warnings_of(&report)
                .iter()
                .any(|w| w.contains("nothing was scanned")),
            "{target:?}: {report}"
        );
        // The per-file skip line comes first: callers that want the reason for
        // a single file (CLI vuln, CLI secure) read `warnings[0]`.
        assert!(
            warnings_of(&report)
                .first()
                .is_some_and(|w| w.starts_with("Skipped") && w.contains("bad.py")),
            "{target:?}: {report}"
        );
    }
}

/// A clean scan keeps the old wire shape: no new keys.
#[test]
fn clean_scan_carries_no_skip_fields() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "ok.py", b"def f(x):\n    return x + 1\n");
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert!(report.get("files_skipped").is_none(), "{report}");
    assert!(report.get("warnings").is_none(), "{report}");
}

/// A single file the engine cannot analyze is skipped with the reason, not
/// returned as an empty report.
#[test]
fn single_uncovered_file_says_why() {
    let tmp = TempDir::new().expect("tempdir");
    let json = write(tmp.path(), "x.json", b"{\"a\": 1}\n");
    let report = scan(&json);
    assert_eq!(count(&report, "files_scanned"), 0, "{report}");
    assert!(
        warnings_of(&report)
            .iter()
            .any(|w| w.contains("does not cover json files")),
        "{report}"
    );
}

/// Puts a directory's mode back on drop, so a failed assertion cannot leave an
/// unreadable folder behind for the tempdir cleanup.
#[cfg(unix)]
struct RestoreMode(std::path::PathBuf);

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// A subfolder the walk cannot read used to vanish from the report (the walk
/// dropped its error): the scan looked complete. It is now counted in
/// `files_skipped` and named in `warnings` (TRDD-78RN8MQH follow-up).
#[cfg(unix)]
#[test]
fn unreadable_subfolder_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", PY_VULN.as_bytes());
    let sub = tmp.path().join("locked");
    std::fs::create_dir(&sub).expect("mkdir");
    write(&sub, "hidden.py", PY_VULN.as_bytes());
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let _restore = RestoreMode(sub.clone());
    // Running as root (or on a filesystem that ignores modes) can still read it.
    if std::fs::read_dir(&sub).is_ok() {
        return;
    }
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    assert!(
        warnings_of(&report).iter().any(|w| w.contains("locked")),
        "the unreadable folder must be named: {report}"
    );
    assert!(
        !warnings_of(&report)
            .iter()
            .any(|w| w.contains("nothing was scanned")),
        "good.py was analyzed: {report}"
    );
}

/// An extensionless script whose shebang names a covered language is analyzed,
/// as a single file and inside a folder.
#[test]
fn shebang_script_is_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    let script = write(
        tmp.path(),
        "runme",
        format!("#!/usr/bin/env python3\n{PY_VULN}").as_bytes(),
    );
    assert!(check_taint_input("t", &script, None).is_ok());
    for target in [script.clone(), tmp.path().to_path_buf()] {
        let report = scan(&target);
        assert_eq!(count(&report, "files_scanned"), 1, "{target:?}: {report}");
        assert!(
            report["findings"].as_array().is_some_and(|f| !f.is_empty()),
            "{target:?}: the shebang script must be analyzed: {report}"
        );
    }
}

/// A shebang for a language the engine does not cover, and a file that has an
/// unknown extension, stay refused.
#[test]
fn uncovered_shebang_and_unknown_extension_stay_refused() {
    let tmp = TempDir::new().expect("tempdir");
    let sh = write(tmp.path(), "run_sh", b"#!/bin/bash\necho hi\n");
    let xyz = write(
        tmp.path(),
        "notes.xyz",
        b"#!/usr/bin/env python3\nprint(1)\n",
    );
    let err = check_taint_input("t", &sh, None).expect_err("bash is not covered");
    assert!(err.contains("does not cover bash files"), "{err}");
    let err = check_taint_input("t", &xyz, None).expect_err("an extension is not sniffed");
    assert!(err.contains("no recognised source extension"), "{err}");
}

// ---- wrappers::secure::run_secure (TRDD-78RN8MQH item 5) ----

fn secure(path: &Path, lang: Option<&str>) -> Value {
    let report = run_secure(path.to_str().expect("utf-8"), lang, false).expect("run_secure is Ok");
    serde_json::to_value(&report).expect("serializes")
}

#[test]
fn run_secure_with_no_coverable_file_says_nothing_was_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.json", b"{\"a\": 1}\n");
    let json = tmp.path().join("a.json");
    for target in [tmp.path().to_path_buf(), json] {
        let report = secure(&target, None);
        assert!(
            warnings_of(&report)
                .iter()
                .any(|w| w.contains("nothing was scanned")),
            "{target:?}: {report}"
        );
        assert_eq!(
            report["summary"]["vulnerabilities_files_scanned"], 0,
            "{target:?}: {report}"
        );
    }
}

#[test]
fn run_secure_reports_skipped_files() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", PY_VULN.as_bytes());
    write(tmp.path(), "bad.py", NOT_UTF8);
    let report = secure(tmp.path(), None);
    assert_eq!(
        report["summary"]["vulnerabilities_files_skipped"], 1,
        "{report}"
    );
    assert!(
        warnings_of(&report).iter().any(|w| w.contains("bad.py")),
        "{report}"
    );
}

/// An unknown language name is reported, not silently dropped, and a known one
/// ("python", not only the extension "py") filters.
#[test]
fn run_secure_language_argument_is_honored() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.py", b"def f(x):\n    return x\n");
    write(
        tmp.path(),
        "b.js",
        b"function f(req) { eval(req.query.x); }\n",
    );
    let has_js = |r: &Value| {
        r["findings"].as_array().is_some_and(|f| {
            f.iter()
                .any(|x| x["file"].as_str().unwrap_or("").ends_with(".js"))
        })
    };

    // Precondition: unfiltered, the .js file has a finding.
    let all = secure(tmp.path(), None);
    assert!(has_js(&all), "fixture must produce a .js finding: {all}");

    let bad = secure(tmp.path(), Some("cobol"));
    assert!(
        warnings_of(&bad).iter().any(|w| w.contains("cobol")),
        "an unknown language must be named: {bad}"
    );

    let py = secure(tmp.path(), Some("python"));
    assert!(
        !has_js(&py),
        "language python must not report the .js file: {py}"
    );
}

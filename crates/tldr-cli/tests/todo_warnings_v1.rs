//! TRDD-Q7VXK3M2 - `tldr todo -f json` must tell "found nothing" from
//! "failed on every file".
//!
//! `analyze_complexity` and `analyze_cohesion_with_options` used to drop each
//! per-file error, so a run where every file failed returned `Ok` with an empty
//! report and the JSON carried no trace of it. Both reports now carry a
//! `warnings` list that `todo` lifts into `TodoReport.warnings`, prefixed with
//! the analysis name.
//!
//! Every assertion is on the exact message PRESENT. The dead-code analysis
//! already lifts `Skipped <path>: ...` for the same files, so a looser check
//! ("some warning names bad.py") passes on the code before the fix.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

/// UTF-16 LE BOM followed by text: refused by both analysers.
const WIDE: &[u8] = b"\xff\xfed\x00e\x00f\x00 \x00f\x00(\x00)\x00:\x00";
/// Invalid UTF-8, no BOM: complexity decodes it lossily, cohesion cannot read it.
const BAD_UTF8: &[u8] = b"class A:\n    def m(self):\n        return \"\x80\x81\"\n";
const GOOD: &[u8] = b"class A:\n    def m(self):\n        return 1\n\ndef f():\n    return 1\n";

fn fixture(files: &[(&str, &[u8])]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for (name, bytes) in files {
        fs::write(dir.path().join(name), bytes).expect("write fixture file");
    }
    dir
}

fn todo_warnings(dir: &Path) -> Vec<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .arg("todo")
        .arg(dir)
        .args(["-f", "json", "-l", "python"])
        .output()
        .expect("tldr todo failed to run");
    assert!(
        output.status.success(),
        "todo must stay exit 0 (degradation stays), stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value =
        serde_json::from_slice(&output.stdout).expect("todo stdout should be valid JSON");
    json["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// File names (not full paths) of the `<analysis>: skipped <path>: <error>`
/// entries, in the order they appear in the payload.
fn skipped_names(warnings: &[String], analysis: &str) -> Vec<String> {
    let prefix = format!("{analysis}: skipped ");
    warnings
        .iter()
        .filter_map(|w| w.strip_prefix(prefix.as_str()))
        .map(|rest| {
            let path = rest.split(": ").next().unwrap_or_default();
            Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect()
}

fn all_failed(analysis: &str, n: usize) -> String {
    format!("{analysis}: nothing was analyzed: {n} of {n} files failed; the empty result is not a clean result")
}

#[test]
fn a_wholly_failed_run_says_so_and_names_every_file_in_sorted_order() {
    let dir = fixture(&[("c.py", WIDE), ("a.py", WIDE), ("b.py", WIDE)]);
    let warnings = todo_warnings(dir.path());

    for analysis in ["complexity", "cohesion"] {
        let prefix = format!("{analysis}: ");
        let first = warnings.iter().find(|w| w.starts_with(&prefix));
        assert_eq!(
            first,
            Some(&all_failed(analysis, 3)),
            "first {analysis} entry, all: {warnings:?}"
        );
        assert_eq!(
            skipped_names(&warnings, analysis),
            ["a.py", "b.py", "c.py"],
            "{analysis} entries must be one per failed file, sorted by path, all: {warnings:?}"
        );
    }
}

#[test]
fn a_partly_failed_run_names_only_the_failed_file_and_does_not_claim_total_failure() {
    let dir = fixture(&[("good.py", GOOD), ("bad.py", WIDE)]);
    let warnings = todo_warnings(dir.path());

    for analysis in ["complexity", "cohesion"] {
        assert_eq!(
            skipped_names(&warnings, analysis),
            ["bad.py"],
            "{analysis}: all: {warnings:?}"
        );
    }
    assert!(
        !warnings.iter().any(|w| w.contains("files failed")),
        "one good file means not every file failed, all: {warnings:?}"
    );
}

#[test]
fn the_skipped_file_list_is_capped_at_20_with_a_count_of_the_rest() {
    let names: Vec<String> = (0..22).map(|i| format!("f{i:02}.py")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), WIDE)).collect();
    let dir = fixture(&files);
    let warnings = todo_warnings(dir.path());

    let expected: Vec<String> = names.iter().take(20).cloned().collect();
    for analysis in ["complexity", "cohesion"] {
        assert!(
            warnings.contains(&all_failed(analysis, 22)),
            "{analysis} header, all: {warnings:?}"
        );
        assert_eq!(
            skipped_names(&warnings, analysis),
            expected,
            "{analysis} must list the first 20 sorted paths, all: {warnings:?}"
        );
        assert!(
            warnings.contains(&format!("{analysis}: and 2 more files skipped")),
            "{analysis} overflow entry, all: {warnings:?}"
        );
    }
}

#[test]
fn a_file_only_cohesion_cannot_read_is_reported_by_cohesion_alone() {
    let dir = fixture(&[("good.py", GOOD), ("bad.py", BAD_UTF8)]);
    let warnings = todo_warnings(dir.path());

    assert_eq!(
        skipped_names(&warnings, "cohesion"),
        ["bad.py"],
        "all: {warnings:?}"
    );
    // Control, paired with the presence check above: complexity decodes the
    // same file lossily, so it must not claim to have skipped it.
    assert!(
        skipped_names(&warnings, "complexity").is_empty(),
        "all: {warnings:?}"
    );
}

#[test]
fn a_clean_run_adds_no_complexity_or_cohesion_warnings() {
    let dir = fixture(&[("good.py", GOOD)]);
    let warnings = todo_warnings(dir.path());
    assert!(
        !warnings
            .iter()
            .any(|w| w.starts_with("complexity: ") || w.starts_with("cohesion: ")),
        "all: {warnings:?}"
    );
}

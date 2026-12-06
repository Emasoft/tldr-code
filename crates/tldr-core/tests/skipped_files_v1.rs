//! TRDD-Q7VXK3M2 - complexity and cohesion must say how many files they
//! skipped, and must say so loudly when nothing was analysed at all.
//!
//! Decision 2026-12-06: one bad file never aborts a run; the skipped files
//! reach the report as `files_skipped` (a count) plus `warnings`, both absent
//! when nothing was skipped; a run in which EVERY file failed stays `Ok` and
//! carries "nothing was analyzed: N of N files failed". Every assertion is on
//! the message or key PRESENT, with the absent-when-clean cases asserted
//! separately.

use std::fs;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;
use tldr_core::quality::cohesion::analyze_cohesion;
use tldr_core::quality::complexity::analyze_complexity;

/// UTF-16 LE BOM followed by text: refused by both analysers.
const WIDE: &[u8] = b"\xff\xfed\x00e\x00f\x00 \x00f\x00(\x00)\x00:\x00";
const GOOD: &[u8] = b"class A:\n    def m(self):\n        return 1\n\ndef f():\n    return 1\n";

fn fixture(files: &[(&str, &[u8])]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for (name, bytes) in files {
        fs::write(dir.path().join(name), bytes).expect("write fixture file");
    }
    dir
}

fn complexity_json(dir: &Path) -> Value {
    let report = analyze_complexity(dir, None, None).expect("a failed file must not abort the run");
    serde_json::to_value(&report).expect("serialize report")
}

fn cohesion_json(dir: &Path) -> Value {
    let report = analyze_cohesion(dir, None, 2).expect("a failed file must not abort the run");
    serde_json::to_value(&report).expect("serialize report")
}

fn warnings_of(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|w| w.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn complexity_all_files_failed_says_nothing_was_analyzed() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = complexity_json(dir.path());
    assert_eq!(v["files_skipped"], 3, "count of skipped files: {v}");
    let warnings = warnings_of(&v);
    assert!(
        warnings
            .first()
            .is_some_and(|w| w.starts_with("complexity: nothing was analyzed: 3 of 3 files failed")),
        "first warning must say nothing was analyzed: {warnings:?}"
    );
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.starts_with("skipped "))
            .count(),
        3,
        "{warnings:?}"
    );
}

#[test]
fn complexity_partial_failure_counts_but_does_not_claim_nothing_analyzed() {
    let dir = fixture(&[("good.py", GOOD), ("a.py", WIDE), ("b.py", WIDE)]);
    let v = complexity_json(dir.path());
    assert_eq!(v["files_skipped"], 2, "{v}");
    let warnings = warnings_of(&v);
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.starts_with("skipped "))
            .count(),
        2,
        "{warnings:?}"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("nothing was analyzed")),
        "{warnings:?}"
    );
    assert!(
        v["functions"].as_array().is_some_and(|f| !f.is_empty()),
        "the good file must still be analysed: {v}"
    );
}

#[test]
fn complexity_all_failed_among_unsupported_files_still_says_so() {
    // Files that are not source code are skipped on purpose: they are neither
    // failures nor attempts, so 2 of 2 attempted files failed.
    let dir = fixture(&[
        ("a.py", WIDE),
        ("b.py", WIDE),
        ("notes.txt", b"notes\n"),
        ("r.md", b"# title\n"),
    ]);
    let v = complexity_json(dir.path());
    let warnings = warnings_of(&v);
    assert_eq!(v["files_skipped"], 2, "{v}");
    assert!(
        warnings
            .first()
            .is_some_and(|w| w.contains("nothing was analyzed: 2 of 2 files failed")),
        "{warnings:?}"
    );
}

#[test]
fn complexity_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = complexity_json(dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

#[test]
fn cohesion_all_files_failed_says_nothing_was_analyzed() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = cohesion_json(dir.path());
    assert_eq!(v["files_skipped"], 3, "{v}");
    let warnings = warnings_of(&v);
    assert!(
        warnings
            .first()
            .is_some_and(|w| w.starts_with("cohesion: nothing was analyzed: 3 of 3 files failed")),
        "{warnings:?}"
    );
}

#[test]
fn cohesion_failures_among_markdown_and_text_still_say_nothing_was_analyzed() {
    // A markdown file has a language but no classes: it is not an attempt that
    // succeeded, so it must not hide that both source files failed.
    let dir = fixture(&[
        ("a.py", WIDE),
        ("b.py", WIDE),
        ("r.md", b"# title\n"),
        ("notes.txt", b"notes\n"),
    ]);
    let v = cohesion_json(dir.path());
    let warnings = warnings_of(&v);
    assert_eq!(v["files_skipped"], 2, "{v}");
    assert!(
        warnings
            .first()
            .is_some_and(|w| w.contains("nothing was analyzed: 2 of 2 files failed")),
        "{warnings:?}"
    );
}

#[test]
fn cohesion_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = cohesion_json(dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

#[test]
fn cohesion_pure_c_headers_are_not_failures() {
    // A `.h` file with no class stays C: no extractor, skipped on purpose. It
    // must produce no warning at all, and no "nothing was analyzed" header.
    let dir = fixture(&[("a.h", b"int f(void);\n"), ("b.h", b"int g(void);\n")]);
    let v = cohesion_json(dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("warnings"), "{v}");
    assert!(!obj.contains_key("files_skipped"), "{v}");
}

#[test]
fn cohesion_failing_sources_next_to_pure_c_headers_still_say_nothing_was_analyzed() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("x.h", b"int f(void);\n")]);
    let v = cohesion_json(dir.path());
    let warnings = warnings_of(&v);
    assert_eq!(v["files_skipped"], 2, "{v}");
    assert!(
        warnings
            .first()
            .is_some_and(|w| w.contains("nothing was analyzed: 2 of 2 files failed")),
        "{warnings:?}"
    );
}

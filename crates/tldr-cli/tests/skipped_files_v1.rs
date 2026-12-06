//! TRDD-Q7VXK3M2 - the commands must report skipped files as a count plus
//! `warnings`, and a run where every file failed must say so (exit 0).
//!
//! Decision 2026-12-06: the run stays exit 0 because an Err would change the
//! exit code of a standalone command on a folder whose only file is
//! unparseable while the same file among others exits 0; one skipped-files
//! warning channel covers both cases. Assertions are on keys and messages
//! PRESENT; the clean cases (keys absent) are asserted separately.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

/// UTF-16 LE BOM followed by text: refused by every analysis.
const WIDE: &[u8] = b"\xff\xfed\x00e\x00f\x00 \x00f\x00(\x00)\x00:\x00";
const GOOD: &[u8] = b"class A:\n    def m(self):\n        return 1\n\ndef f():\n    return 1\n";

fn fixture(files: &[(&str, &[u8])]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for (name, bytes) in files {
        fs::write(dir.path().join(name), bytes).expect("write fixture file");
    }
    dir
}

fn run(args: &[&str], dir: &Path, format: &str) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .arg(dir)
        .args(["-f", format])
        .output()
        .expect("tldr failed to run");
    assert!(
        output.status.success(),
        "{args:?} must stay exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn json_of(args: &[&str], dir: &Path) -> Value {
    let output = run(args, dir, "json");
    serde_json::from_slice(&output.stdout).expect("stdout should be valid JSON")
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

fn has(warnings: &[String], needle: &str) -> bool {
    warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn cohesion_cli_failures_among_markdown_say_nothing_was_analyzed() {
    let dir = fixture(&[
        ("a.py", WIDE),
        ("b.py", WIDE),
        ("r.md", b"# title\n"),
        ("notes.txt", b"notes\n"),
    ]);
    let v = json_of(&["cohesion"], dir.path());
    assert_eq!(v["files_skipped"], 2, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "cohesion: nothing was analyzed: 2 of 2 files failed"),
        "{w:?}"
    );
}

#[test]
fn cohesion_cli_all_files_failed_text_names_count_and_message() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE)]);
    let out = run(&["cohesion"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("nothing was analyzed: 2 of 2 files failed"),
        "{text}"
    );
}

#[test]
fn cohesion_cli_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["cohesion"], dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

#[test]
fn dead_all_files_failed_says_nothing_was_analyzed() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = json_of(&["dead"], dir.path());
    assert_eq!(v["files_skipped"], 3, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "dead: nothing was analyzed: 3 of 3 files failed"),
        "{w:?}"
    );
    let out = run(&["dead"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("nothing was analyzed: 3 of 3 files failed"),
        "{text}"
    );
}

#[test]
fn dead_partial_failure_does_not_claim_nothing_analyzed() {
    let dir = fixture(&[("good.py", GOOD), ("a.py", WIDE)]);
    let v = json_of(&["dead"], dir.path());
    assert_eq!(v["files_skipped"], 1, "{v}");
    let w = warnings_of(&v);
    assert!(has(&w, "a.py"), "the skipped file must be named: {w:?}");
    assert!(!has(&w, "nothing was analyzed"), "{w:?}");
}

#[test]
fn todo_all_files_failed_counts_files_and_names_every_analysis() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = json_of(&["todo", "-l", "python"], dir.path());
    // 3 files, not the number of warning lines the three analyses produce.
    assert_eq!(v["files_skipped"], 3, "{v}");
    let w = warnings_of(&v);
    for analysis in ["dead", "complexity", "cohesion"] {
        assert!(
            has(
                &w,
                &format!("{analysis}: nothing was analyzed: 3 of 3 files failed")
            ),
            "{analysis} missing in {w:?}"
        );
    }
    let out = run(&["todo", "-l", "python"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Files skipped: 3 "), "{text}");
}

#[test]
fn todo_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["todo", "-l", "python"], dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

/// Invalid UTF-8: complexity and smells read it lossily, cohesion cannot.
const BAD_UTF8: &[u8] = b"class A:\n    def m(self):\n        return \"\x80\x81\"\n";

#[test]
fn cohesion_cli_failing_sources_next_to_pure_c_header_say_nothing_was_analyzed() {
    // TRDD-MYB7R6UC: a header with no class stays C, no extractor: skipped on
    // purpose, so it must not count as an attempt that succeeded.
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("x.h", b"int f(void);\n")]);
    let v = json_of(&["cohesion"], dir.path());
    assert_eq!(v["files_skipped"], 2, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "cohesion: nothing was analyzed: 2 of 2 files failed"),
        "{w:?}"
    );
}

#[test]
fn health_json_and_text_name_files_the_dead_analysis_skipped() {
    let dir = fixture(&[("good.py", GOOD), ("a.py", WIDE)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    let dead = &v["details"]["dead"]["details"];
    assert_eq!(dead["files_skipped"], 1, "{v}");
    let w = warnings_of(dead);
    assert!(has(&w, "skipped ") && has(&w, "a.py"), "{w:?}");
    let out = run(&["health", "-l", "python"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Skipped:") && text.contains("dead 1"),
        "{text}"
    );
}

#[test]
fn health_all_files_failed_says_nothing_was_analyzed_for_dead() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    let error = v["details"]["dead"]["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("nothing was analyzed: 2 of 2 files failed"),
        "{v}"
    );
}

#[test]
fn health_clean_run_has_no_skipped_line_or_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    assert!(
        v["details"]["dead"]["details"]
            .get("files_skipped")
            .is_none(),
        "{v}"
    );
    let out = run(&["health", "-l", "python"], dir.path(), "text");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("Skipped:"));
}

#[test]
fn smells_names_files_the_cohesion_pass_skipped() {
    // Cohesion cannot read BAD_UTF8, the smells scan itself can: before the
    // fix the report carried no warning at all.
    let dir = fixture(&[("good.py", GOOD), ("a.py", BAD_UTF8)]);
    // `--deep` is what runs the low-cohesion and cognitive-complexity passes.
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        w.iter()
            .any(|x| x.starts_with("cohesion: skipped ") && x.contains("a.py")),
        "{w:?}"
    );
}

#[test]
fn smells_clean_run_has_no_cohesion_warning() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        !w.iter()
            .any(|x| x.starts_with("cohesion: ") || x.starts_with("complexity: ")),
        "{w:?}"
    );
}

#[test]
fn smells_deep_lists_an_unreadable_file_once_per_pass_with_its_own_reason() {
    // The base scan, the cohesion pass and the complexity pass each skip a
    // UTF-16 file for their own reason; the report keeps one entry per pass
    // (as `todo` does) instead of merging reasons.
    let dir = fixture(&[("good.py", GOOD), ("m.py", WIDE)]);
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        w.iter()
            .any(|x| x.starts_with("Skipped ") && x.contains("m.py")),
        "{w:?}"
    );
    assert!(
        w.iter()
            .any(|x| x.starts_with("cohesion: skipped ") && x.contains("m.py")),
        "{w:?}"
    );
    assert!(
        w.iter()
            .any(|x| x.starts_with("complexity: skipped ") && x.contains("m.py")),
        "{w:?}"
    );
}

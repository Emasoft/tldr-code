//! Small command fixes (task small-command-fixes, 2026-12-06).
//!
//! 1. `tldr patterns --max-files 0` is documented as "unlimited" but analysed
//!    0 files.
//! 2. `tldr tree` text output printed garbled branch prefixes.
//! 3. `tldr cohesion` rebuilt the core report in its own type and dropped the
//!    per-file `warnings` list (TRDD-Q7VXK3M2), so an all-failed run looked
//!    like a clean empty one.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

/// Invalid UTF-8, no BOM: cohesion cannot read it.
const BAD_UTF8: &[u8] = b"class A:\n    def m(self):\n        return \"\x80\x81\"\n";
const GOOD: &[u8] = b"class A:\n    def m(self):\n        return 1\n";

fn tldr(args: &[&str], target: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tldr"))
        .env("NO_COLOR", "1")
        .args(args)
        .arg(target)
        .output()
        .expect("tldr failed to run")
}

fn write_files(dir: &Path, files: &[(&str, &[u8])]) {
    for (name, bytes) in files {
        let file = dir.join(name);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).expect("create fixture folder");
        }
        fs::write(file, bytes).expect("write fixture file");
    }
}

// ---------------------------------------------------------------- patterns

#[test]
fn patterns_max_files_zero_means_unlimited() {
    let dir = TempDir::new().expect("tempdir");
    write_files(
        dir.path(),
        &[("a.py", b"def f():\n    return 1\n"), ("b.py", b"x = 1\n")],
    );

    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(["patterns", "--max-files", "0", "-f", "json"])
        .arg(dir.path())
        .output()
        .expect("tldr patterns failed to run");
    assert!(output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).expect("patterns stdout is JSON");
    assert_eq!(
        json["metadata"]["files_analyzed"], 2,
        "--max-files 0 must analyse every file, got: {json}"
    );
}

#[test]
fn patterns_max_files_cap_still_applies() {
    let dir = TempDir::new().expect("tempdir");
    write_files(dir.path(), &[("a.py", b"x = 1\n"), ("b.py", b"y = 2\n")]);

    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(["patterns", "--max-files", "1", "-f", "json"])
        .arg(dir.path())
        .output()
        .expect("tldr patterns failed to run");
    assert!(output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).expect("patterns stdout is JSON");
    assert_eq!(json["metadata"]["files_analyzed"], 1, "got: {json}");
}

// -------------------------------------------------------------------- tree

fn tree_text(dir: &Path) -> Vec<String> {
    let output = tldr(&["tree", "-f", "text"], dir);
    assert!(output.status.success());
    // The text writer ends the tree with one blank line (unchanged behaviour);
    // compare the tree lines only.
    String::from_utf8(output.stdout)
        .expect("tree text is UTF-8")
        .trim_end()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn tree_text_flat_folder_aligns_branches() {
    let root = TempDir::new().expect("tempdir");
    let dir = root.path().join("flat");
    write_files(
        &dir,
        &[("auth.py", b"x = 1\n"), ("main.ts", b"let a = 1;\n")],
    );

    assert_eq!(
        tree_text(&dir),
        ["[D] flat", "|-- [F] auth.py", "`-- [F] main.ts"]
    );
}

#[test]
fn tree_text_nested_folders_carry_the_right_continuation_prefixes() {
    let root = TempDir::new().expect("tempdir");
    let dir = root.path().join("nest");
    write_files(
        &dir,
        &[
            ("a/b/deep.py", b"x\n"),
            ("a/one.py", b"x\n"),
            ("c/two.py", b"x\n"),
            ("top.py", b"x\n"),
        ],
    );

    assert_eq!(
        tree_text(&dir),
        [
            "[D] nest",
            "|-- [D] a",
            "|   |-- [D] b",
            "|   |   `-- [F] deep.py",
            "|   `-- [F] one.py",
            "|-- [D] c",
            "|   `-- [F] two.py",
            "`-- [F] top.py",
        ]
    );
}

#[test]
fn tree_json_is_unchanged() {
    let root = TempDir::new().expect("tempdir");
    let dir = root.path().join("flat");
    write_files(&dir, &[("auth.py", b"x = 1\n")]);

    let output = tldr(&["tree", "-f", "json"], &dir);
    assert!(output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).expect("tree stdout is JSON");
    assert_eq!(json["name"], "flat");
    assert_eq!(json["children"][0]["name"], "auth.py");
}

// ---------------------------------------------------------------- cohesion

fn cohesion_json(target: &Path) -> Value {
    let output = tldr(&["cohesion", "-f", "json"], target);
    assert!(
        output.status.success(),
        "cohesion must stay exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cohesion stdout is JSON")
}

fn warnings_of(json: &Value) -> Vec<String> {
    json["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn cohesion_names_the_file_it_could_not_read() {
    let dir = TempDir::new().expect("tempdir");
    write_files(dir.path(), &[("good.py", GOOD), ("bad.py", BAD_UTF8)]);

    let warnings = warnings_of(&cohesion_json(dir.path()));
    assert_eq!(
        warnings.len(),
        1,
        "one failed file, one entry: {warnings:?}"
    );
    assert!(
        warnings[0].starts_with("skipped ") && warnings[0].contains("bad.py"),
        "{warnings:?}"
    );
}

#[test]
fn cohesion_says_so_when_every_file_failed() {
    let dir = TempDir::new().expect("tempdir");
    write_files(dir.path(), &[("bad.py", BAD_UTF8)]);

    let warnings = warnings_of(&cohesion_json(dir.path()));
    assert_eq!(
        warnings.first().map(String::as_str),
        Some("cohesion: nothing was analyzed: 1 of 1 files failed; the empty result is not a clean result"),
        "{warnings:?}"
    );
    assert!(
        warnings[1].starts_with("skipped ") && warnings[1].contains("bad.py"),
        "{warnings:?}"
    );
}

#[test]
fn cohesion_single_non_python_file_keeps_the_core_warnings() {
    let dir = TempDir::new().expect("tempdir");
    let file = dir.path().join("bad.ts");
    fs::write(&file, b"class A { m() { return \"\x80\x81\"; } }\n").expect("write fixture");

    let warnings = warnings_of(&cohesion_json(&file));
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("skipped ") && w.contains("bad.ts")),
        "{warnings:?}"
    );
}

#[test]
fn cohesion_clean_run_omits_the_warnings_key() {
    let dir = TempDir::new().expect("tempdir");
    write_files(dir.path(), &[("good.py", GOOD)]);

    let json = cohesion_json(dir.path());
    assert!(json.get("warnings").is_none(), "{json}");
}

#[test]
fn cohesion_text_mode_prints_the_warnings() {
    let dir = TempDir::new().expect("tempdir");
    write_files(dir.path(), &[("good.py", GOOD), ("bad.py", BAD_UTF8)]);

    let output = tldr(&["cohesion", "-f", "text"], dir.path());
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Warnings:"), "{text}");
    assert!(
        text.lines()
            .any(|l| l.contains("skipped") && l.contains("bad.py")),
        "{text}"
    );
}

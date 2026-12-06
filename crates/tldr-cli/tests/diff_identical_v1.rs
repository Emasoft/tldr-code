//! diff-identical-v1 — regression tests for issue #32 (TRDD-Z2KC3HZ7).
//!
//! `tldr diff a b` reported `identical: true` for differing files whose
//! change sits outside any function (Markdown prose, JSON/YAML values, a
//! top-level constant, an import, a comment). Without `--semantic-only`,
//! `identical` must be true only when the file bytes are equal.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const MD_A: &str = "# Title\n\nAlpha line.\n\n## Section\n\nOne.\n";
const MD_B: &str = "# Title\n\nBeta line, changed.\n\n## Section\n\nTwo.\nThree.\n";

const PY_A: &str = "X = 1\n\n\ndef f():\n    return 1\n";
const PY_CONST: &str = "X = 2\n\n\ndef f():\n    return 1\n";
const PY_IMPORT: &str = "import os\nX = 1\n\n\ndef f():\n    return 1\n";
const PY_COMMENT: &str = "X = 1\n# a new top-level comment\n\n\ndef f():\n    return 1\n";
const PY_WS: &str = "X = 1\n\n\ndef f():\n    return 1\n\n\n";
const PY_CRLF: &str = "X = 1\r\n\r\n\r\ndef f():\r\n    return 1\r\n";
const PY_SPACING: &str = "X=1\n\n\ndef f():\n    return 1\n";

fn tldr() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

fn write(dir: &Path, name: &str, content: &str) -> String {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(&p, content).expect("write fixture");
    p.display().to_string()
}

/// Run `tldr diff a b -g <g> [--semantic-only] --format json -q`; return the
/// parsed report and the exit code.
fn diff_json(a: &str, b: &str, g: &str, semantic_only: bool) -> (Value, i32) {
    let mut cmd = tldr();
    cmd.args(["diff", a, b, "-g", g]);
    if semantic_only {
        cmd.arg("--semantic-only");
    }
    let out = cmd
        .args(["--format", "json", "-q"])
        .output()
        .expect("spawn tldr diff");
    let code = out.status.code().expect("exit code");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        let msg = format!(
            "diff {} {} -g {}: bad JSON ({}), stdout={}, stderr={}",
            a,
            b,
            g,
            e,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Value::String(msg)
    });
    assert!(v.is_object(), "not a JSON object: {}", v);
    (v, code)
}

fn diff_text(a: &str, b: &str, g: &str) -> String {
    let out = tldr()
        .args(["diff", a, b, "-g", g, "--format", "text", "-q"])
        .output()
        .expect("spawn tldr diff");
    assert_eq!(out.status.code(), Some(0));
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn total_changes(v: &Value) -> u64 {
    v["summary"]["total_changes"]
        .as_u64()
        .expect("summary.total_changes")
}

fn assert_differs(v: &Value, ctx: &str) {
    assert_eq!(v["identical"], Value::Bool(false), "{ctx}: {v}");
    assert!(total_changes(v) > 0, "{ctx}: total_changes is 0: {v}");
    assert!(
        !v["changes"].as_array().expect("changes").is_empty(),
        "{ctx}: no changes listed: {v}"
    );
}

const FILE_GRANULARITIES: [&str; 5] = ["function", "statement", "token", "expression", "class"];

#[test]
fn markdown_reproducer_differs_at_every_granularity() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", MD_A);
    let b = write(d.path(), "b.md", MD_B);
    for g in FILE_GRANULARITIES {
        let (v, code) = diff_json(&a, &b, g, false);
        assert_eq!(code, 0, "{g}");
        assert_differs(&v, &format!("md -g {g}"));
        // `granularity` keeps the value the user asked for.
        assert_eq!(v["granularity"], Value::String(g.to_string()), "{g}");
        if g == "token" || g == "expression" {
            assert!(v.get("fallback_granularity").is_none(), "{g}: {v}");
        } else {
            // Markdown is a text format: the fallback is the line comparison.
            assert_eq!(
                v["fallback_granularity"],
                Value::String("line".into()),
                "{g}: {v}"
            );
        }
    }
}

#[test]
fn markdown_reproducer_lists_both_changed_hunks_with_their_text() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", MD_A);
    let b = write(d.path(), "b.md", MD_B);
    let (v, _) = diff_json(&a, &b, "function", false);
    let changes = v["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 2, "{v}");
    assert_eq!(changes[0]["change_type"], "update", "{v}");
    assert_eq!(changes[0]["old_text"], "Alpha line.", "{v}");
    assert_eq!(changes[0]["new_text"], "Beta line, changed.", "{v}");
    assert_eq!(changes[0]["old_location"]["line"], 3, "{v}");
    assert_eq!(changes[0]["new_location"]["line"], 3, "{v}");
    assert_eq!(changes[1]["old_text"], "One.", "{v}");
    assert_eq!(changes[1]["new_text"], "Two.\nThree.", "{v}");
    assert_eq!(changes[1]["old_location"]["line"], 7, "{v}");
    assert_eq!(changes[1]["new_location"]["line"], 7, "{v}");
    assert_eq!(v["summary"]["total_changes"], 2, "{v}");
}

#[test]
fn line_fallback_reports_inserted_and_deleted_lines_and_crlf_only_stays_bytes() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", "one\ntwo\nthree\nfour\n");
    let b = write(d.path(), "b.md", "one\nthree\nfour\nfive\n");
    let (v, _) = diff_json(&a, &b, "function", false);
    let changes = v["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 2, "{v}");
    assert_eq!(changes[0]["change_type"], "delete", "{v}");
    assert_eq!(changes[0]["old_text"], "two", "{v}");
    assert_eq!(changes[0]["old_location"]["line"], 2, "{v}");
    assert_eq!(changes[1]["change_type"], "insert", "{v}");
    assert_eq!(changes[1]["new_text"], "five", "{v}");
    assert_eq!(changes[1]["new_location"]["line"], 4, "{v}");
    // A CRLF-only difference is not a line difference: one bytes Format change.
    let c = write(d.path(), "c.md", "one\r\ntwo\r\nthree\r\nfour\r\n");
    let (v, _) = diff_json(&a, &c, "function", false);
    let changes = v["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 1, "{v}");
    assert_eq!(changes[0]["change_type"], "format", "{v}");
    assert_eq!(v["fallback_granularity"], "bytes", "{v}");
}

#[test]
fn code_files_over_64_kb_fall_back_to_the_line_comparison() {
    let d = TempDir::new().expect("tempdir");
    let mut body = String::new();
    for i in 0..8000 {
        body.push_str(&format!("value_{i:05} = {i}\n"));
    }
    assert!(body.len() > 64 * 1024);
    let small_a = write(
        d.path(),
        "small_a.py",
        "X = 1\n\n\ndef f():\n    return 1\n",
    );
    let small_b = write(
        d.path(),
        "small_b.py",
        "X = 2\n\n\ndef f():\n    return 1\n",
    );
    let (v, _) = diff_json(&small_a, &small_b, "function", false);
    assert_eq!(v["fallback_granularity"], "token", "{v}");
    let big_a = write(d.path(), "big_a.py", &body);
    let big_b = write(
        d.path(),
        "big_b.py",
        &body.replace("value_04000 = 4000", "value_04000 = 9"),
    );
    let (v, _) = diff_json(&big_a, &big_b, "function", false);
    assert_differs(&v, "big py");
    assert_eq!(v["fallback_granularity"], "line", "{v}");
    let changes = v["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 1, "{v}");
    assert_eq!(changes[0]["old_text"], "value_04000 = 4000", "{v}");
    assert_eq!(changes[0]["old_location"]["line"], 4001, "{v}");
}

#[test]
fn small_code_files_with_many_changed_lines_use_the_line_comparison() {
    let d = TempDir::new().expect("tempdir");
    // 750 lines (about 15 KB): every name changed, so 1,500 changed lines. The token diff
    // took about 4 s and 565 MB here (debug build); the line comparison is immediate.
    let mut body = String::new();
    for i in 0..750 {
        body.push_str(&format!("CONSTANT_{i:04} = {i}\n"));
    }
    body.push_str("\n\ndef f():\n    return 1\n");
    assert!(body.len() < 64 * 1024);
    let a = write(d.path(), "a.py", &body);
    let b = write(d.path(), "b.py", &body.replace("CONSTANT_", "CONSTANS_"));
    let (v, _) = diff_json(&a, &b, "function", false);
    assert_differs(&v, "many changed lines");
    assert_eq!(v["fallback_granularity"], "line", "{v}");
    // A handful of changed lines still uses the token diff.
    let c = write(
        d.path(),
        "c.py",
        &body.replace("CONSTANT_0001 =", "CONSTANT_ONE ="),
    );
    let (v, _) = diff_json(&a, &c, "function", false);
    assert_eq!(v["fallback_granularity"], "token", "{v}");
}

#[test]
fn large_line_diffs_use_the_bounded_scan_and_still_list_each_hunk() {
    let d = TempDir::new().expect("tempdir");
    // 5,000 x 5,000 lines is above the cell ceiling of the Wu diff: the linear scan runs.
    let mut body = String::new();
    for i in 0..5000 {
        body.push_str(&format!("line {i:05}\n"));
    }
    let a = write(d.path(), "a.md", &body);
    let edited = body
        .replace("line 00100\n", "line changed A\n")
        .replace("line 04000\n", "line changed B\nline extra\n");
    let b = write(d.path(), "b.md", &edited);
    let (v, _) = diff_json(&a, &b, "function", false);
    assert_eq!(v["fallback_granularity"], "line", "{v}");
    let changes = v["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 2, "{v}");
    assert_eq!(changes[0]["old_text"], "line 00100", "{v}");
    assert_eq!(changes[0]["old_location"]["line"], 101, "{v}");
    assert_eq!(changes[1]["old_text"], "line 04000", "{v}");
    assert_eq!(changes[1]["new_text"], "line changed B\nline extra", "{v}");
    assert_eq!(changes[1]["old_location"]["line"], 4001, "{v}");
    // Nothing resynchronises: one hunk covers the rest, still reported as a change.
    let mut other = String::new();
    for i in 0..5000 {
        other.push_str(&format!("other {i:05}\n"));
    }
    let c = write(d.path(), "c.md", &other);
    let (v, _) = diff_json(&a, &c, "function", false);
    assert_eq!(v["fallback_granularity"], "line", "{v}");
    assert_eq!(v["changes"].as_array().expect("changes").len(), 1, "{v}");
}

#[test]
fn json_and_yaml_values_differ_at_default_granularity() {
    let d = TempDir::new().expect("tempdir");
    let ja = write(d.path(), "a.json", "{\"k\": 1, \"s\": \"x\"}\n");
    let jb = write(d.path(), "b.json", "{\"k\": 2, \"s\": \"x\"}\n");
    let (v, _) = diff_json(&ja, &jb, "function", false);
    assert_differs(&v, "json -g function");
    let ya = write(d.path(), "a.yaml", "k: 1\ns: x\n");
    let yb = write(d.path(), "b.yaml", "k: 2\ns: x\n");
    let (v, _) = diff_json(&ya, &yb, "function", false);
    assert_differs(&v, "yaml -g function");
}

#[test]
fn python_top_level_changes_outside_functions_differ() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.py", PY_A);
    for (name, body) in [
        ("const", PY_CONST),
        ("import", PY_IMPORT),
        ("comment", PY_COMMENT),
    ] {
        let b = write(d.path(), &format!("b_{name}.py"), body);
        for g in FILE_GRANULARITIES {
            let (v, code) = diff_json(&a, &b, g, false);
            assert_eq!(code, 0);
            assert_differs(&v, &format!("py {name} -g {g}"));
        }
    }
}

#[test]
fn whitespace_only_is_not_identical_and_reports_one_format_change() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.py", PY_A);
    for (name, body) in [("ws", PY_WS), ("crlf", PY_CRLF), ("spacing", PY_SPACING)] {
        let b = write(d.path(), &format!("b_{name}.py"), body);
        for g in FILE_GRANULARITIES {
            let (v, _) = diff_json(&a, &b, g, false);
            let ctx = format!("py {name} -g {g}");
            assert_eq!(v["identical"], Value::Bool(false), "{ctx}: {v}");
            let changes = v["changes"].as_array().expect("changes");
            assert_eq!(changes.len(), 1, "{ctx}: {v}");
            assert_eq!(changes[0]["change_type"], "format", "{ctx}: {v}");
            assert_eq!(v["summary"]["formats"], 1, "{ctx}: {v}");
            assert_eq!(v["summary"]["semantic_changes"], 0, "{ctx}: {v}");
        }
    }
}

#[test]
fn byte_equal_files_are_identical_at_every_granularity() {
    let d = TempDir::new().expect("tempdir");
    for (name, body) in [("md", MD_A), ("py", PY_A)] {
        let a = write(d.path(), &format!("a.{name}"), body);
        let b = write(d.path(), &format!("b.{name}"), body);
        for g in FILE_GRANULARITIES {
            let (v, code) = diff_json(&a, &b, g, false);
            assert_eq!(code, 0);
            assert_eq!(v["identical"], Value::Bool(true), "{name} -g {g}: {v}");
            assert_eq!(total_changes(&v), 0, "{name} -g {g}: {v}");
            assert!(
                v.get("fallback_granularity").is_none(),
                "{name} -g {g}: {v}"
            );
        }
    }
}

#[test]
fn semantic_only_hides_formatting_but_not_content() {
    let d = TempDir::new().expect("tempdir");
    // Formatting-only difference stays hidden under --semantic-only.
    let a = write(d.path(), "a.py", PY_A);
    let ws = write(d.path(), "ws.py", PY_WS);
    let cm = write(d.path(), "cm.py", PY_COMMENT);
    for g in ["function", "statement", "class"] {
        let (v, _) = diff_json(&a, &ws, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "-g {g} ws: {v}");
        let (v, _) = diff_json(&a, &cm, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "-g {g} comment: {v}");
    }
    // A top-level constant change is content, not formatting.
    let ct = write(d.path(), "ct.py", PY_CONST);
    for g in ["function", "statement", "class"] {
        let (v, _) = diff_json(&a, &ct, g, true);
        assert_differs(&v, &format!("py const --semantic-only -g {g}"));
    }
    // A content difference in a file with no functions is not formatting.
    let ma = write(d.path(), "a.md", MD_A);
    let mb = write(d.path(), "b.md", MD_B);
    let (v, _) = diff_json(&ma, &mb, "function", true);
    assert_differs(&v, "md --semantic-only");
}

#[test]
fn semantic_only_hides_a_comment_only_edit_at_every_granularity() {
    // TRDD-7QZZLAG8: token and expression level reported the comment as an update
    // while the other levels called the files identical.
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.py", PY_A);
    let added = write(d.path(), "added.py", PY_COMMENT);
    let old = write(d.path(), "old.py", "# one\nX = 1\n");
    let new = write(d.path(), "new.py", "# two\nX = 1\n");
    let mixed = write(d.path(), "mixed.py", "# two\nX = 2\n");
    for g in FILE_GRANULARITIES {
        for (x, y, what) in [
            (&a, &added, "added comment"),
            (&old, &new, "edited comment"),
        ] {
            let (v, code) = diff_json(x, y, g, true);
            assert_eq!(code, 0, "{what} -g {g}");
            assert_eq!(v["identical"], Value::Bool(true), "{what} -g {g}: {v}");
            assert_eq!(total_changes(&v), 0, "{what} -g {g}: {v}");
        }
        // Without the flag the comment edit is a difference.
        let (v, _) = diff_json(&old, &new, g, false);
        assert_differs(&v, &format!("comment edit -g {g}"));
        // A comment edit next to a code edit still reports the code edit.
        let (v, _) = diff_json(&old, &mixed, g, true);
        assert_differs(&v, &format!("comment and code edit --semantic-only -g {g}"));
    }
}

#[test]
fn semantic_only_does_not_hide_indentation_or_string_whitespace_changes() {
    let d = TempDir::new().expect("tempdir");
    // Python: a statement moved into a block changes only its indentation.
    let ia = write(
        d.path(),
        "ia.py",
        "def f(x):\n    y = 0\n    if x:\n        y = 1\n    return y\n",
    );
    let ib = write(
        d.path(),
        "ib.py",
        "def f(x):\n    y = 0\n    if x:\n        y = 1\n        return y\n",
    );
    // Whitespace inside a string literal is content.
    let sa = write(
        d.path(),
        "sa.py",
        "X = \"a b\"\n\n\ndef f():\n    return 1\n",
    );
    let sb = write(
        d.path(),
        "sb.py",
        "X = \"a  b\"\n\n\ndef f():\n    return 1\n",
    );
    for g in ["function", "statement", "class"] {
        let (v, _) = diff_json(&ia, &ib, g, true);
        assert_differs(&v, &format!("py indentation --semantic-only -g {g}"));
        let (v, _) = diff_json(&sa, &sb, g, true);
        assert_differs(&v, &format!("py string whitespace --semantic-only -g {g}"));
    }
}

#[test]
fn text_mode_shows_the_fallback_and_the_format_change() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", MD_A);
    let b = write(d.path(), "b.md", MD_B);
    let t = diff_text(&a, &b, "function");
    assert!(t.contains("Identical: false"), "{t}");
    assert!(t.contains("Granularity used: line"), "{t}");
    assert!(!t.contains("No structural changes detected"), "{t}");

    let pa = write(d.path(), "a.py", PY_A);
    let pb = write(d.path(), "b.py", PY_WS);
    let t = diff_text(&pa, &pb, "function");
    assert!(t.contains("Identical: false"), "{t}");
    assert!(t.contains("  F "), "{t}");

    let same = write(d.path(), "same.md", MD_A);
    let t = diff_text(&a, &same, "function");
    assert!(t.contains("Identical: true"), "{t}");
    assert!(!t.contains("Granularity used"), "{t}");
}

fn two_dirs(a_files: &[(&str, &str)], b_files: &[(&str, &str)]) -> (TempDir, String, String) {
    let d = TempDir::new().expect("tempdir");
    for (n, c) in a_files {
        write(d.path(), &format!("a/{n}"), c);
    }
    for (n, c) in b_files {
        write(d.path(), &format!("b/{n}"), c);
    }
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    (d, a, b)
}

#[test]
fn directory_forms_never_report_differing_files_as_identical() {
    // Top-level constant changed in a file with a function.
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_CONST)]);
    for g in ["file", "module", "class"] {
        let (v, code) = diff_json(&a, &b, g, false);
        assert_eq!(code, 0);
        assert_eq!(v["identical"], Value::Bool(false), "dir -g {g} const: {v}");
    }
    // Whitespace-only change.
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_WS)]);
    for g in ["file", "module", "class"] {
        let (v, _) = diff_json(&a, &b, g, false);
        assert_eq!(v["identical"], Value::Bool(false), "dir -g {g} ws: {v}");
    }
    // An added file at class granularity.
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_A), ("n.py", PY_A)]);
    let (v, _) = diff_json(&a, &b, "class", false);
    assert_eq!(
        v["identical"],
        Value::Bool(false),
        "dir -g class added: {v}"
    );
    // Equal directories stay identical.
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_A)]);
    for g in ["file", "module", "class"] {
        let (v, _) = diff_json(&a, &b, g, false);
        assert_eq!(v["identical"], Value::Bool(true), "dir -g {g} same: {v}");
    }
}

#[test]
fn directory_forms_with_semantic_only_hide_formatting_not_content() {
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_WS)]);
    for g in ["file", "module", "class"] {
        let (v, _) = diff_json(&a, &b, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "dir -g {g} ws: {v}");
    }
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_COMMENT)]);
    for g in ["file", "module", "class"] {
        let (v, _) = diff_json(&a, &b, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "dir -g {g} comment: {v}");
    }
    let (_d, a, b) = two_dirs(&[("m.py", PY_A)], &[("m.py", PY_CONST)]);
    for g in ["file", "module", "class"] {
        let (v, _) = diff_json(&a, &b, g, true);
        assert_eq!(v["identical"], Value::Bool(false), "dir -g {g} const: {v}");
    }
}

#[test]
fn word_only_markdown_edit_is_a_line_change_at_every_granularity() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", "# Title\n\nAlpha line.\n");
    let b = write(d.path(), "b.md", "# Title\n\nBeta line.\n");
    for g in ["function", "token", "expression"] {
        let (v, _) = diff_json(&a, &b, g, false);
        let ctx = format!("md word-only -g {g}");
        assert_differs(&v, &ctx);
        assert_eq!(v["fallback_granularity"], "line", "{ctx}: {v}");
        let changes = v["changes"].as_array().expect("changes");
        assert_eq!(changes.len(), 1, "{ctx}: {v}");
        assert_eq!(changes[0]["old_text"], "Alpha line.", "{ctx}: {v}");
        assert_eq!(changes[0]["new_text"], "Beta line.", "{ctx}: {v}");
        assert_eq!(changes[0]["old_location"]["line"], 3, "{ctx}: {v}");
    }
}

#[test]
fn class_directory_pair_that_fails_to_parse_is_not_identical_when_bytes_differ() {
    let d = TempDir::new().expect("tempdir");
    // Not valid UTF-8: the per-file class diff fails to read it.
    fs::create_dir_all(d.path().join("a")).expect("mkdir a");
    fs::create_dir_all(d.path().join("b")).expect("mkdir b");
    fs::write(d.path().join("a/m.py"), [0xffu8, 0xfe, 0x41]).expect("write a");
    fs::write(d.path().join("b/m.py"), [0xffu8, 0xfd, 0x42]).expect("write b");
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    let (v, _) = diff_json(&a, &b, "class", false);
    assert_eq!(v["identical"], Value::Bool(false), "differing bytes: {v}");
    // The same invalid bytes on both sides stay identical.
    fs::write(d.path().join("b/m.py"), [0xffu8, 0xfe, 0x41]).expect("rewrite b");
    let (v, _) = diff_json(&a, &b, "class", false);
    assert_eq!(v["identical"], Value::Bool(true), "equal bytes: {v}");
}

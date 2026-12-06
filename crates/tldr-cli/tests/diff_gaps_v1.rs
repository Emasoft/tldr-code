//! diff-gaps-v1 — regression tests for TRDD-DTRI819U (left over from TRDD-ETIAOVBO).
//!
//! Without `--semantic-only`, a file diff whose bytes differ must report at least
//! one change that shows where, in every format and at every file granularity (plain
//! text, CSV, TSV and log files have no grammar: they used to fail with "Unsupported
//! language"). Folder diffs must compare a broken symlink by its link target text,
//! and must read the non-source files inside a symlinked folder.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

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
/// exit code and the parsed report (the stderr text when stdout is not JSON).
fn run_diff(a: &str, b: &str, g: &str, semantic_only: bool) -> (i32, Value) {
    let mut cmd = tldr();
    cmd.args(["diff", a, b, "-g", g]);
    if semantic_only {
        cmd.arg("--semantic-only");
    }
    // why: a symlink-cycle regression made the walk run for minutes; a bounded wait
    // fails the test instead of hanging the suite.
    let out = cmd
        .args(["--format", "json", "-q"])
        .timeout(std::time::Duration::from_secs(120))
        .output()
        .expect("spawn tldr diff (within 120 s)");
    let code = out.status.code().expect("exit code");
    let v = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        Value::String(format!(
            "no JSON: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
    });
    (code, v)
}

fn diff_text(a: &str, b: &str, g: &str) -> String {
    let out = tldr()
        .args(["diff", a, b, "-g", g, "--format", "text", "-q"])
        .output()
        .expect("spawn tldr diff");
    assert_eq!(out.status.code(), Some(0), "text diff -g {g}");
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn total_changes(v: &Value) -> u64 {
    v["summary"]["total_changes"]
        .as_u64()
        .expect("summary.total_changes")
}

const FILE_GRANULARITIES: [&str; 5] = ["function", "statement", "token", "expression", "class"];

/// (extension, side A, side B, line of the single changed line, old text, new text)
const NO_GRAMMAR: [(&str, &str, &str, u64, &str, &str); 4] = [
    ("txt", "one\ntwo\nthree\n", "one\n2\nthree\n", 2, "two", "2"),
    (
        "csv",
        "x,y\n1,hello world\n",
        "x,y\n1,hello there\n",
        2,
        "1,hello world",
        "1,hello there",
    ),
    (
        "tsv",
        "x\ty\n1\thello world\n",
        "x\ty\n1\thello there\n",
        2,
        "1\thello world",
        "1\thello there",
    ),
    (
        "log",
        "start\nline hello world\n",
        "start\nline hello there\n",
        2,
        "line hello world",
        "line hello there",
    ),
];

#[test]
fn no_grammar_formats_report_a_line_change_at_every_file_granularity() {
    let d = TempDir::new().expect("tempdir");
    for (ext, body_a, body_b, line, old, new) in NO_GRAMMAR {
        let a = write(d.path(), &format!("a.{ext}"), body_a);
        let b = write(d.path(), &format!("b.{ext}"), body_b);
        for g in FILE_GRANULARITIES {
            for semantic_only in [false, true] {
                let ctx = format!("{ext} -g {g} semantic_only={semantic_only}");
                let (code, v) = run_diff(&a, &b, g, semantic_only);
                assert_eq!(code, 0, "{ctx}: {v}");
                assert_eq!(v["identical"], Value::Bool(false), "{ctx}: {v}");
                assert_eq!(v["fallback_granularity"], "line", "{ctx}: {v}");
                assert_eq!(v["granularity"], g, "{ctx}: {v}");
                assert_eq!(total_changes(&v), 1, "{ctx}: {v}");
                let c = &v["changes"][0];
                assert_eq!(c["change_type"], "update", "{ctx}: {v}");
                assert_eq!(c["old_text"], old, "{ctx}: {v}");
                assert_eq!(c["new_text"], new, "{ctx}: {v}");
                assert_eq!(c["old_location"]["line"], line, "{ctx}: {v}");
                assert_eq!(c["new_location"]["line"], line, "{ctx}: {v}");
            }
        }
    }
}

#[test]
fn no_grammar_formats_with_equal_bytes_are_identical() {
    let d = TempDir::new().expect("tempdir");
    for (ext, body_a, _, _, _, _) in NO_GRAMMAR {
        let a = write(d.path(), &format!("a.{ext}"), body_a);
        let b = write(d.path(), &format!("b.{ext}"), body_a);
        for g in FILE_GRANULARITIES {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "{ext} -g {g}: {v}");
            assert_eq!(v["identical"], Value::Bool(true), "{ext} -g {g}: {v}");
            assert!(v.get("fallback_granularity").is_none(), "{ext} -g {g}: {v}");
        }
    }
}

#[test]
fn no_grammar_formats_whitespace_only_is_a_difference_or_hidden_by_semantic_only() {
    let d = TempDir::new().expect("tempdir");
    for (ext, body_a, _, _, _, _) in NO_GRAMMAR {
        // Trailing spaces and blank lines: a line change, hidden by `--semantic-only`.
        let padded = format!("{}   \n\n\n", body_a.trim_end());
        let a = write(d.path(), &format!("a.{ext}"), body_a);
        let b = write(d.path(), &format!("b.{ext}"), &padded);
        // Line endings only: one `format` change, also hidden by `--semantic-only`.
        let crlf = write(
            d.path(),
            &format!("crlf.{ext}"),
            &body_a.replace('\n', "\r\n"),
        );
        for g in FILE_GRANULARITIES {
            let ctx = format!("{ext} -g {g}");
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "{ctx}: {v}");
            assert_eq!(v["identical"], Value::Bool(false), "{ctx}: {v}");
            // Same split as for Markdown: the line comparison where it is the first
            // fallback, one `format` change where it only runs after the token level.
            let expected = if g == "token" || g == "expression" {
                "bytes"
            } else {
                "line"
            };
            assert_eq!(v["fallback_granularity"], expected, "{ctx}: {v}");
            let (code, v) = run_diff(&a, &b, g, true);
            assert_eq!(code, 0, "{ctx} semantic-only: {v}");
            assert_eq!(v["identical"], Value::Bool(true), "{ctx} so: {v}");

            let (code, v) = run_diff(&a, &crlf, g, false);
            assert_eq!(code, 0, "{ctx} crlf: {v}");
            assert_eq!(v["identical"], Value::Bool(false), "{ctx} crlf: {v}");
            assert_eq!(v["fallback_granularity"], "bytes", "{ctx} crlf: {v}");
            assert_eq!(v["changes"][0]["change_type"], "format", "{ctx} crlf: {v}");
            let (_, v) = run_diff(&a, &crlf, g, true);
            assert_eq!(v["identical"], Value::Bool(true), "{ctx} crlf so: {v}");
        }
    }
}

/// A word-only edit in a text format with a grammar is a content change at
/// token and expression level too, with and without `--semantic-only`.
#[test]
fn word_edits_in_formats_with_a_grammar_differ_at_token_and_expression() {
    let d = TempDir::new().expect("tempdir");
    let cases: [(&str, &str, &str); 8] = [
        (
            "md",
            "# T\n\nhello world today.\n",
            "# T\n\nhello there today.\n",
        ),
        (
            "json",
            "{\"a\": \"hello world\"}\n",
            "{\"a\": \"hello there\"}\n",
        ),
        ("yaml", "a: hello world\n", "a: hello there\n"),
        ("toml", "a = \"hello world\"\n", "a = \"hello there\"\n"),
        (
            "xml",
            "<r><a>hello world</a></r>\n",
            "<r><a>hello there</a></r>\n",
        ),
        ("html", "<p>hello world</p>\n", "<p>hello there</p>\n"),
        ("css", "a { color: red; }\n", "a { color: blue; }\n"),
        (
            "tex",
            "\\section{hello world}\n",
            "\\section{hello there}\n",
        ),
    ];
    for (ext, body_a, body_b) in cases {
        let a = write(d.path(), &format!("a.{ext}"), body_a);
        let b = write(d.path(), &format!("b.{ext}"), body_b);
        for g in ["token", "expression"] {
            for semantic_only in [false, true] {
                let ctx = format!("{ext} -g {g} semantic_only={semantic_only}");
                let (code, v) = run_diff(&a, &b, g, semantic_only);
                assert_eq!(code, 0, "{ctx}: {v}");
                assert_eq!(v["identical"], Value::Bool(false), "{ctx}: {v}");
                assert!(total_changes(&v) > 0, "{ctx}: {v}");
                assert!(
                    !v["changes"].as_array().expect("changes").is_empty(),
                    "{ctx}: {v}"
                );
            }
        }
    }
}

/// Markdown trailing spaces and blank lines stay hidden by `--semantic-only`
/// at token and expression level.
#[test]
fn markdown_whitespace_only_is_identical_with_semantic_only_at_token_level() {
    let d = TempDir::new().expect("tempdir");
    let a = write(d.path(), "a.md", "# T\n\nhello world\n");
    let b = write(d.path(), "b.md", "# T\n\nhello world   \n\n\n");
    for g in ["function", "token", "expression"] {
        let (_, v) = run_diff(&a, &b, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "md -g {g}: {v}");
    }
}

// ---------------------------------------------------------------------------
// Text mode wording of the fallback
// ---------------------------------------------------------------------------

const PY_A: &str = "X = 1\n\n\ndef f():\n    return 1\n";
const PY_CONST: &str = "X = 2\n\n\ndef f():\n    return 1\n";
const PY_WS: &str = "X = 1\n\n\ndef f():\n    return 1\n\n\n";

const FALLBACK_TAIL: &str = " (the requested granularity found no change, but the contents differ)";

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
fn text_mode_names_the_fallback_used() {
    let d = TempDir::new().expect("tempdir");
    // line
    let a = write(d.path(), "a.md", "# T\n\nAlpha.\n");
    let b = write(d.path(), "b.md", "# T\n\nBeta.\n");
    for g in ["function", "token", "class"] {
        let t = diff_text(&a, &b, g);
        assert!(
            t.contains(&format!("Granularity used: line{FALLBACK_TAIL}\n")),
            "line -g {g}: {t}"
        );
    }
    // a file with no grammar
    let a = write(d.path(), "a.txt", "one\ntwo\n");
    let b = write(d.path(), "b.txt", "one\n2\n");
    let t = diff_text(&a, &b, "token");
    assert!(
        t.contains(&format!("Granularity used: line{FALLBACK_TAIL}\n")),
        "txt: {t}"
    );
    // token
    let a = write(d.path(), "a.py", PY_A);
    let b = write(d.path(), "b.py", PY_CONST);
    let t = diff_text(&a, &b, "function");
    assert!(
        t.contains(&format!("Granularity used: token{FALLBACK_TAIL}\n")),
        "token: {t}"
    );
    // bytes
    let b = write(d.path(), "ws.py", PY_WS);
    let t = diff_text(&a, &b, "function");
    assert!(
        t.contains(&format!("Granularity used: bytes{FALLBACK_TAIL}\n")),
        "bytes: {t}"
    );
    // files
    let (_d2, da, db) = two_dirs(
        &[("m.py", PY_A), ("README.md", "one\n")],
        &[("m.py", PY_A), ("README.md", "two\n")],
    );
    for g in ["class", "file", "module", "architecture"] {
        let t = diff_text(&da, &db, g);
        assert!(
            t.contains(&format!("Granularity used: files{FALLBACK_TAIL}\n")),
            "files -g {g}: {t}"
        );
    }
}

fn big_python(first_constant: u32) -> String {
    let mut s = format!("X = {first_constant}\n");
    for i in 0..3000 {
        s.push_str(&format!("\n\ndef f{i}():\n    return {i}\n"));
    }
    assert!(
        s.len() > 64 * 1024,
        "fixture must exceed the 64 KB token limit"
    );
    s
}

/// A folder pair whose files fall back differently reports every value used, in
/// path order, joined by a comma, with no repeat. `line,files` cannot occur: the
/// non-source files are compared only when no source file differs, and a source
/// file with a fallback always carries a change.
#[test]
fn mixed_fallbacks_in_a_class_folder_diff_are_listed_in_path_order() {
    let big_a = big_python(1);
    let big_b = big_python(2);
    let (_d, a, b) = two_dirs(
        &[("big.py", &big_a), ("small.py", PY_A), ("small2.py", PY_A)],
        &[
            ("big.py", &big_b),
            ("small.py", PY_CONST),
            ("small2.py", PY_CONST),
        ],
    );
    for _ in 0..2 {
        let (code, v) = run_diff(&a, &b, "class", false);
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["identical"], Value::Bool(false), "{v}");
        assert_eq!(v["fallback_granularity"], "line,token", "{v}");
    }
    let t = diff_text(&a, &b, "class");
    assert!(
        t.contains(&format!("Granularity used: line,token{FALLBACK_TAIL}\n")),
        "{t}"
    );
    // The reverse path order gives the reverse value order.
    let (_d, a, b) = two_dirs(
        &[("a_small.py", PY_A), ("b_big.py", &big_a)],
        &[("a_small.py", PY_CONST), ("b_big.py", &big_b)],
    );
    let (_, v) = run_diff(&a, &b, "class", false);
    assert_eq!(v["fallback_granularity"], "token,line", "{v}");
}

#[test]
fn line_and_files_never_occur_together_because_non_source_files_wait_for_source_ones() {
    // A source file with a top-level change (line or token fallback) and a changed
    // Markdown file: only the source change is reported at the folder levels.
    let big_a = big_python(1);
    let big_b = big_python(2);
    let (_d, a, b) = two_dirs(
        &[("big.py", &big_a), ("README.md", "one\n")],
        &[("big.py", &big_b), ("README.md", "two\n")],
    );
    let (_, v) = run_diff(&a, &b, "class", false);
    assert_eq!(v["fallback_granularity"], "line", "{v}");
    // TRDD-7QZZLAG8: the changed README is not listed, but it is counted.
    assert_eq!(v["unlisted_changed_files"], 1, "{v}");
}

fn unlisted(v: &Value) -> Option<u64> {
    v.get("unlisted_changed_files").and_then(Value::as_u64)
}

/// TRDD-7QZZLAG8: when the chosen level lists its own changes, the other files that
/// differ are counted (byte comparison), so the report says it is not the whole list.
#[test]
fn folder_diffs_count_the_changed_files_they_do_not_list() {
    // class, file, module: a changed source file, a changed README, an added notes.txt
    let (_d, a, b) = two_dirs(
        &[("m.py", PY_A), ("README.md", "one\n")],
        &[
            ("m.py", PY_CONST),
            ("README.md", "two\n"),
            ("notes.txt", "n\n"),
        ],
    );
    for g in ["class", "file", "module"] {
        let (code, v) = run_diff(&a, &b, g, false);
        assert_eq!(code, 0, "-g {g}: {v}");
        assert_eq!(v["identical"], Value::Bool(false), "-g {g}: {v}");
        assert!(
            v.get("fallback_granularity").is_none_or(|f| f != "files"),
            "-g {g}: {v}"
        );
        assert_eq!(unlisted(&v), Some(2), "-g {g}: {v}");
    }
    // architecture: an added directory is listed; the changed README and the new
    // source file inside it are counted.
    let (_d, a, b) = two_dirs(
        &[("pkg/m.py", PY_A), ("README.md", "one\n")],
        &[
            ("pkg/m.py", PY_A),
            ("README.md", "two\n"),
            ("svc/new.py", PY_A),
        ],
    );
    let (_, v) = run_diff(&a, &b, "architecture", false);
    assert_eq!(
        v["arch_changes"].as_array().expect("arch_changes").len(),
        1,
        "{v}"
    );
    assert_eq!(unlisted(&v), Some(2), "{v}");
    // Text mode says so too.
    let t = diff_text(&a, &b, "architecture");
    assert!(
        t.contains("Other files differ but are not listed: 2"),
        "{t}"
    );
}

#[test]
fn the_unlisted_count_is_absent_when_every_changed_file_is_listed() {
    // Only a README differs: the files comparison lists it, nothing is left over.
    let (_d, a, b) = two_dirs(
        &[("m.py", PY_A), ("README.md", "one\n")],
        &[("m.py", PY_A), ("README.md", "two\n")],
    );
    for g in ["class", "file", "module", "architecture"] {
        let (_, v) = run_diff(&a, &b, g, false);
        assert_eq!(v["fallback_granularity"], "files", "-g {g}: {v}");
        assert!(unlisted(&v).is_none(), "-g {g}: {v}");
    }
    // Only a source file differs: no other file differs.
    let (_d, a, b) = two_dirs(
        &[("m.py", PY_A), ("README.md", "one\n")],
        &[("m.py", PY_CONST), ("README.md", "one\n")],
    );
    for g in ["class", "file", "module"] {
        let (_, v) = run_diff(&a, &b, g, false);
        assert!(unlisted(&v).is_none(), "-g {g}: {v}");
    }
    let t = diff_text(&a, &b, "class");
    assert!(!t.contains("not listed"), "{t}");
}
// ---------------------------------------------------------------------------
// Folder forms: broken symlinks and symlinked folders
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod symlinks {
    use super::*;
    use std::os::unix::fs::symlink;

    const LEVELS: [&str; 4] = ["class", "file", "module", "architecture"];

    fn listed(v: &Value, g: &str) -> Vec<String> {
        let (field, key) = match g {
            "file" => ("file_changes", "relative_path"),
            "module" => ("module_changes", "module_path"),
            _ => ("changes", "name"),
        };
        v[field]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c[key].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn base() -> (TempDir, String, String) {
        let d = TempDir::new().expect("tempdir");
        write(d.path(), "a/m.py", PY_A);
        write(d.path(), "b/m.py", PY_A);
        let a = d.path().join("a").display().to_string();
        let b = d.path().join("b").display().to_string();
        (d, a, b)
    }

    fn assert_lists(v: &Value, g: &str, rel: &str, ctx: &str) {
        assert_eq!(v["identical"], Value::Bool(false), "{ctx} -g {g}: {v}");
        assert!(
            listed(v, g).iter().any(|n| n == rel),
            "{ctx} -g {g}: {rel} not listed: {v}"
        );
    }

    #[test]
    fn broken_symlinks_are_compared_by_their_link_target() {
        for name in ["dangling", "dangling.py", "dangling.md"] {
            // Same link text on both sides: identical.
            let (d, a, b) = base();
            symlink("missing-target", d.path().join("a").join(name)).expect("link a");
            symlink("missing-target", d.path().join("b").join(name)).expect("link b");
            for g in LEVELS {
                let (code, v) = run_diff(&a, &b, g, false);
                assert_eq!(code, 0, "{name} same -g {g}: {v}");
                assert_eq!(v["identical"], Value::Bool(true), "{name} same -g {g}: {v}");
            }
            // Different link text: changed.
            let (d, a, b) = base();
            symlink("target-one", d.path().join("a").join(name)).expect("link a");
            symlink("target-two", d.path().join("b").join(name)).expect("link b");
            for g in LEVELS {
                let (_, v) = run_diff(&a, &b, g, false);
                assert_lists(&v, g, name, "changed target");
            }
        }
    }

    #[test]
    fn broken_symlink_added_removed_or_replaced_by_a_file_is_listed() {
        for name in ["dangling", "dangling.py"] {
            // Added on side B, and the same pair reversed (removed).
            let (d, a, b) = base();
            symlink("missing-target", d.path().join("b").join(name)).expect("link b");
            for g in LEVELS {
                let (_, v) = run_diff(&a, &b, g, false);
                assert_lists(&v, g, name, "added");
                let (_, v) = run_diff(&b, &a, g, false);
                assert_lists(&v, g, name, "removed");
            }
            // A broken link on one side, a regular file with the same name on the other.
            let (d, a, b) = base();
            symlink("missing-target", d.path().join("a").join(name)).expect("link a");
            write(d.path(), &format!("b/{name}"), "missing-target");
            for g in LEVELS {
                let (_, v) = run_diff(&a, &b, g, false);
                assert_lists(&v, g, name, "link vs file");
                let (_, v) = run_diff(&b, &a, g, false);
                assert_lists(&v, g, name, "file vs link");
            }
        }
    }

    #[test]
    fn non_source_files_inside_a_symlinked_folder_are_compared() {
        let (d, a, b) = base();
        write(d.path(), "out_a/docs/guide.md", "one\n");
        write(d.path(), "out_b/docs/guide.md", "two\n");
        symlink(d.path().join("out_a"), d.path().join("a/linked")).expect("link a");
        symlink(d.path().join("out_b"), d.path().join("b/linked")).expect("link b");
        for g in LEVELS {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "-g {g}: {v}");
            assert_lists(&v, g, "linked/docs/guide.md", "symlinked folder");
        }
        // Equal content behind the links: identical.
        write(d.path(), "out_b/docs/guide.md", "one\n");
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(v["identical"], Value::Bool(true), "equal -g {g}: {v}");
        }
    }

    #[test]
    fn a_link_that_leaves_the_folder_is_read_under_its_own_relative_path() {
        let (d, a, b) = base();
        write(d.path(), "elsewhere/notes.txt", "outside\n");
        symlink(d.path().join("elsewhere"), d.path().join("a/ext")).expect("link a");
        write(d.path(), "other/notes.txt", "different\n");
        symlink(d.path().join("other"), d.path().join("b/ext")).expect("link b");
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_lists(&v, g, "ext/notes.txt", "outside link");
        }
    }

    #[test]
    fn a_symlink_cycle_ends_and_lists_no_path_twice() {
        let (d, a, b) = base();
        write(d.path(), "a/docs/n.md", "one\n");
        write(d.path(), "b/docs/n.md", "two\n");
        // Each cycle points at the folder itself, or at an ancestor of the link.
        for side in ["a", "b"] {
            symlink(".", d.path().join(side).join("loop")).expect("self link");
            symlink("..", d.path().join(side).join("docs").join("up")).expect("up link");
        }
        for g in LEVELS {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "-g {g}: {v}");
            assert_lists(&v, g, "docs/n.md", "cycle");
            let names = listed(&v, g);
            let mut sorted = names.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(names.len(), sorted.len(), "-g {g}: repeated path: {v}");
        }
    }

    /// A link to a folder above the compared one is not followed (it would read
    /// unrelated folders), but the link itself is compared by its target path.
    #[test]
    fn a_link_to_a_folder_above_the_compared_one_is_compared_not_followed() {
        let (d, a, b) = base();
        symlink("..", d.path().join("a").join("up")).expect("up link");
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_lists(&v, g, "up", "one side only");
            assert_eq!(listed(&v, g).len(), 1, "followed the link -g {g}: {v}");
        }
        symlink("..", d.path().join("b").join("up")).expect("up link");
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(v["identical"], Value::Bool(true), "both sides -g {g}: {v}");
        }
    }

    // -----------------------------------------------------------------------
    // TRDD-91K2JZVV: cross-linked folders (pnpm node_modules shape)
    // -----------------------------------------------------------------------

    /// Layers of the generated cross-linked store: each folder links to both folders
    /// of the next layer, so there are 2^LAYERS routes to the last layer.
    const LAYERS: usize = 8;

    /// `<root>/store/l<i>_<j>`: a `doc.md` and links `a`, `b` to the next layer's two
    /// folders (relative links, as in a pnpm store). `doc_of(i, j)` is the text of
    /// each `doc.md`. With `top`, `<root>/top` links to the first folder. With
    /// `reverse`, folders are created in the opposite order.
    fn build_store(root: &Path, doc_of: &dyn Fn(usize, usize) -> String, top: bool, reverse: bool) {
        let mut cells: Vec<(usize, usize)> = (0..LAYERS)
            .flat_map(|i| (0..2).map(move |j| (i, j)))
            .collect();
        if reverse {
            cells.reverse();
        }
        for (i, j) in cells {
            let dir = root.join(format!("store/l{i}_{j}"));
            fs::create_dir_all(&dir).expect("mkdir store folder");
            fs::write(dir.join("doc.md"), doc_of(i, j)).expect("write doc");
            if i + 1 < LAYERS {
                symlink(format!("../l{}_0", i + 1), dir.join("a")).expect("link a");
                symlink(format!("../l{}_1", i + 1), dir.join("b")).expect("link b");
            }
        }
        if top {
            symlink("store/l0_0", root.join("top")).expect("top link");
        }
    }

    fn same_doc(i: usize, j: usize) -> String {
        format!("doc {i} {j}\n")
    }

    fn other_doc(i: usize, j: usize) -> String {
        if (i, j) == (LAYERS - 1, 0) {
            "changed\n".to_string()
        } else {
            same_doc(i, j)
        }
    }

    fn side(d: &TempDir, name: &str) -> String {
        d.path().join(name).display().to_string()
    }

    #[test]
    fn cross_linked_folders_in_the_tree_are_listed_once() {
        let d = TempDir::new().expect("tempdir");
        build_store(&d.path().join("a"), &same_doc, true, false);
        build_store(&d.path().join("b"), &other_doc, true, true);
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "-g {g}: {v}");
            assert_eq!(
                listed(&v, g),
                vec![format!("store/l{}_0/doc.md", LAYERS - 1)],
                "-g {g}: {v}"
            );
        }
    }

    #[test]
    fn identical_cross_linked_trees_are_identical_whatever_the_creation_order() {
        let d = TempDir::new().expect("tempdir");
        build_store(&d.path().join("a"), &same_doc, true, false);
        build_store(&d.path().join("b"), &same_doc, true, true);
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "-g {g}: {v}");
            assert_eq!(v["identical"], Value::Bool(true), "-g {g}: {v}");
        }
    }

    /// A store outside the compared folder, reached by two links: every store folder
    /// is read once, under the first link that reaches it.
    #[test]
    fn a_cross_linked_store_outside_the_tree_is_listed_once() {
        let d = TempDir::new().expect("tempdir");
        for (name, doc_of) in [
            ("a", &same_doc as &dyn Fn(usize, usize) -> String),
            ("b", &other_doc),
        ] {
            let out = d.path().join(format!("out_{name}"));
            build_store(&out, doc_of, false, false);
            let root = d.path().join(name);
            fs::create_dir_all(&root).expect("mkdir root");
            symlink(out.join("store/l0_0"), root.join("link_a")).expect("link_a");
            symlink(out.join("store/l0_1"), root.join("link_b")).expect("link_b");
        }
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (code, v) = run_diff(&a, &b, g, false);
            assert_eq!(code, 0, "-g {g}: {v}");
            let names = listed(&v, g);
            assert_eq!(names.len(), 1, "-g {g}: {v}");
            assert!(
                // The last-layer folder `l<LAYERS-1>_0` is reached first by the all-`a` route
                // of the first link; the other routes to it are not read.
                names[0] == format!("link_a{}/doc.md", "/a".repeat(LAYERS - 1)),
                "-g {g}: {v}"
            );
        }
    }

    #[test]
    fn a_folder_link_present_on_one_side_only_is_listed() {
        let d = TempDir::new().expect("tempdir");
        build_store(&d.path().join("a"), &same_doc, true, false);
        build_store(&d.path().join("b"), &same_doc, true, false);
        symlink("l0_0", d.path().join("a/store/extra")).expect("extra link");
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(
                listed(&v, g),
                vec!["store/extra".to_string()],
                "-g {g}: {v}"
            );
            let (_, v) = run_diff(&b, &a, g, false);
            assert_eq!(
                listed(&v, g),
                vec!["store/extra".to_string()],
                "-g {g} rev: {v}"
            );
        }
    }

    /// The walk skips tool data (`.git`, ...), so a link into it is followed: its target
    /// is the same path on both sides, but the files behind it differ.
    #[test]
    fn a_link_into_skipped_tool_data_compares_the_files_behind_it() {
        let d = TempDir::new().expect("tempdir");
        for (name, text) in [("a", "one\n"), ("b", "two\n")] {
            write(d.path(), &format!("{name}/.git/hooks/doc.md"), text);
            symlink(".git/hooks", d.path().join(name).join("hooks")).expect("link");
        }
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(listed(&v, g), vec!["hooks/doc.md"], "-g {g}: {v}");
        }
    }

    /// A folder link given as an absolute path into its own tree names a different
    /// path on each side, but the same place inside the tree: equal.
    #[test]
    fn absolute_links_into_the_own_tree_compare_equal() {
        let d = TempDir::new().expect("tempdir");
        for name in ["a", "b"] {
            write(d.path(), &format!("{name}/real/doc.md"), "same\n");
            symlink(
                d.path().join(name).join("real"),
                d.path().join(name).join("lnk"),
            )
            .expect("absolute link");
        }
        let (a, b) = (side(&d, "a"), side(&d, "b"));
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(v["identical"], Value::Bool(true), "-g {g}: {v}");
        }
        // The link points elsewhere inside the tree on one side: changed.
        write(d.path(), "b/other/doc.md", "same\n");
        fs::remove_file(d.path().join("b/lnk")).expect("rm link");
        symlink(d.path().join("b/other"), d.path().join("b/lnk")).expect("relink");
        for g in LEVELS {
            let (_, v) = run_diff(&a, &b, g, false);
            assert_eq!(v["identical"], Value::Bool(false), "-g {g}: {v}");
            assert!(
                listed(&v, g).iter().any(|n| n == "lnk"),
                "-g {g}: lnk not listed: {v}"
            );
        }
    }
}

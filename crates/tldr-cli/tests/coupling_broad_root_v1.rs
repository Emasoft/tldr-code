//! coupling-broad-root-v1 (TRDD-0M2P188T): `tldr coupling <file_a> <file_b>`
//! built a project call graph over the deepest common ancestor of the two
//! files. For two files in two different temp folders that is the system temp
//! folder itself, so the command read every source file in it, for minutes
//! on a busy machine. Now a broad common ancestor (filesystem root, home
//! folder, system temp folder) skips that phase and the report says so in an
//! additive `call_graph_skipped` field (JSON) and a `Note:` line (text).
//!
//! The system temp folder is pointed at a private folder through `TMPDIR`
//! (honoured by `std::env::temp_dir()`), so no test reads the real one.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// Wall-clock bound for each child: a recurrence of the hang fails the test
/// instead of stalling the suite.
const CHILD_TIMEOUT: Duration = Duration::from_secs(120);

fn write(p: &Path, body: &str) {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir -p");
    }
    fs::write(p, body).expect("write fixture");
}

/// `<base>/a/x.py`, `<base>/b/y.py` plus decoy sources under `<base>/decoy`
/// (a few hundred small files: all of them are read when the whole of `<base>`
/// is scanned, none of them when only the two files are).
fn build_pair(base: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let a = base.join("a").join("x.py");
    let b = base.join("b").join("y.py");
    write(&a, "def alpha():\n    return 1\n");
    write(
        &b,
        "from x import alpha\n\ndef beta():\n    return alpha()\n",
    );
    for i in 0..300 {
        write(
            &base.join("decoy").join(format!("m{i}.py")),
            &format!("def f{i}(a):\n    return g{i}(a)\n\ndef g{i}(a):\n    return f{i}(a)\n"),
        );
    }
    (a, b)
}

fn run_coupling(tmpdir: &Path, a: &Path, b: &Path, extra: &[&str]) -> std::process::Output {
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env("TMPDIR", tmpdir)
        .arg("coupling")
        .arg(a)
        .arg(b)
        .args(extra)
        .timeout(CHILD_TIMEOUT)
        .output()
        .expect("tldr coupling must finish within the wall-clock bound");
    assert!(
        out.status.success(),
        "tldr coupling failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

#[test]
fn pair_in_two_temp_subfolders_skips_call_graph_and_says_so() {
    let base = tempfile::tempdir().expect("tempdir");
    let (a, b) = build_pair(base.path());
    let out = run_coupling(base.path(), &a, &b, &["--format", "json", "-q"]);
    let v: Value = serde_json::from_slice(&out.stdout).expect("coupling JSON");
    let reason = v.get("call_graph_skipped").and_then(|x| x.as_str()).expect(
        "a pair whose common folder is the system temp folder must report call_graph_skipped",
    );
    assert!(
        reason.contains("system temp folder"),
        "reason must name the broad root, got: {reason}"
    );
    // The report is still produced from the two files alone.
    assert_eq!(v["b_to_a"]["count"], 1, "AST-derived count must survive");
    assert_eq!(v["total_calls"], 1);
}

#[test]
fn pair_in_two_temp_subfolders_text_output_has_note_line() {
    let base = tempfile::tempdir().expect("tempdir");
    let (a, b) = build_pair(base.path());
    let out = run_coupling(base.path(), &a, &b, &["--format", "text"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Note: cross-file call graph skipped:"),
        "text output must say the call graph was skipped, got:\n{text}"
    );
}

#[test]
fn pair_in_ordinary_folder_keeps_call_graph_and_schema() {
    // The folder holding the pair is NOT the temp folder (the child's TMPDIR
    // is a different, empty folder), so nothing is skipped and the JSON has
    // exactly the original keys.
    let project = tempfile::tempdir().expect("tempdir");
    let other_tmp = tempfile::tempdir().expect("tempdir");
    let (a, b) = build_pair(project.path());
    let out = run_coupling(other_tmp.path(), &a, &b, &["--format", "json", "-q"]);
    let v: Value = serde_json::from_slice(&out.stdout).expect("coupling JSON");
    let obj = v.as_object().expect("JSON object");
    assert!(
        !obj.contains_key("call_graph_skipped"),
        "ordinary pair must not carry call_graph_skipped: {v}"
    );
    let mut keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "a_to_b",
            "b_to_a",
            "coupling_score",
            "path_a",
            "path_b",
            "total_calls",
            "verdict"
        ]
    );
    let text = run_coupling(other_tmp.path(), &a, &b, &["--format", "text"]);
    assert!(
        !String::from_utf8_lossy(&text.stdout).contains("call graph skipped"),
        "ordinary pair must not print the skip note"
    );
}

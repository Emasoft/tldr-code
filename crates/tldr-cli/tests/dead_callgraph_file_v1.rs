//! dead-callgraph-file-v1 (TRDD-7ZUNHAHA) - `tldr dead --call-graph FILE` on a
//! file that exists exited 2 with "Path not found": the call-graph builder only
//! takes a directory. It must work on the file and keep the report scoped to it.

use std::fs;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

fn tldr(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .output()
        .expect("tldr failed to run")
}

fn json_ok(args: &[&str]) -> Value {
    let output = tldr(args);
    assert!(
        output.status.success(),
        "{args:?} must exit 0, got {:?}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout should be valid JSON")
}

fn listed(v: &Value, name: &str) -> bool {
    ["dead_functions", "possibly_dead"].iter().any(|key| {
        v[key]
            .as_array()
            .is_some_and(|a| a.iter().any(|f| f["name"] == name))
    })
}

#[test]
fn call_graph_on_an_existing_file_works_and_stays_scoped_to_it() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(
        dir.path().join("a.py"),
        "def used():\n    return 1\n\ndef unused_fn():\n    return 2\n\nused()\n",
    )
    .unwrap();
    fs::write(dir.path().join("b.py"), "def other():\n    return 3\n").unwrap();
    let file = dir.path().join("a.py");

    let v = json_ok(&["dead", "--call-graph", file.to_str().unwrap(), "-f", "json"]);
    assert_eq!(v["functions_analyzed"], 2, "only a.py is analyzed: {v}");
    assert!(listed(&v, "unused_fn"), "{v}");
    assert!(
        !listed(&v, "other"),
        "sibling b.py must not be reported: {v}"
    );
}

#[test]
fn call_graph_on_a_file_counts_callers_in_sibling_files() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(dir.path().join("a.py"), "def helper():\n    return 1\n").unwrap();
    let file = dir.path().join("a.py");
    let alone = json_ok(&["dead", "--call-graph", file.to_str().unwrap(), "-f", "json"]);
    assert!(listed(&alone, "helper"), "no caller anywhere: {alone}");

    fs::write(
        dir.path().join("b.py"),
        "from a import helper\n\ndef run():\n    return helper()\n\nrun()\n",
    )
    .unwrap();
    let v = json_ok(&["dead", "--call-graph", file.to_str().unwrap(), "-f", "json"]);
    assert!(!listed(&v, "helper"), "called from b.py: {v}");
}

#[test]
fn call_graph_on_a_js_file_counts_callers_in_sibling_files() {
    // No `-l`: the language of a file given by path must come from its extension.
    let dir = TempDir::new().expect("tempdir");
    fs::write(
        dir.path().join("a.js"),
        "export function helper() { return 1; }\n",
    )
    .unwrap();
    let file = dir.path().join("a.js");
    let alone = json_ok(&["dead", "--call-graph", file.to_str().unwrap(), "-f", "json"]);
    assert!(listed(&alone, "helper"), "no caller anywhere: {alone}");

    fs::write(
        dir.path().join("b.js"),
        "import { helper } from \"./a.js\";\nexport function run() { return helper(); }\nrun();\n",
    )
    .unwrap();
    let v = json_ok(&["dead", "--call-graph", file.to_str().unwrap(), "-f", "json"]);
    assert!(!listed(&v, "helper"), "called from b.js: {v}");
}

#[test]
fn call_graph_on_a_use_server_file_keeps_the_directive_tag() {
    // The single-file read of the directive tag (ebdae8b2) had no test: this
    // path always exited 2 before dead-callgraph-file-v1. No `-l`: the language
    // must come from the file extension. The control file has the same function
    // without the directive, so the tag is what keeps `action` alive.
    let dir = TempDir::new().expect("tempdir");
    let body = "export async function action() { return 1; }\n";
    let tagged = dir.path().join("action.js");
    fs::write(&tagged, format!("\"use server\";\n{body}")).unwrap();
    let plain = dir.path().join("plain.js");
    fs::write(&plain, body).unwrap();

    let v = json_ok(&[
        "dead",
        "--call-graph",
        tagged.to_str().unwrap(),
        "-f",
        "json",
    ]);
    assert_eq!(v["functions_analyzed"], 1, "{v}");
    assert!(
        !listed(&v, "action"),
        "a \"use server\" action is an entry point: {v}"
    );

    let control = json_ok(&[
        "dead",
        "--call-graph",
        plain.to_str().unwrap(),
        "-f",
        "json",
    ]);
    assert!(
        listed(&control, "action"),
        "no directive, no caller: {control}"
    );
}

#[test]
fn call_graph_on_a_missing_path_still_fails_with_path_not_found() {
    let dir = TempDir::new().expect("tempdir");
    let missing = dir.path().join("nope.py");
    let output = tldr(&["dead", "--call-graph", missing.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Path not found"));
}

#[test]
fn call_graph_on_a_bare_file_name_works_from_inside_its_folder() {
    // A bare name has `Path::parent() == Some("")`: an empty base path made
    // every extraction fail with "Path not found: " (empty path), exit 0 and
    // files_skipped 1 (call-graph path). Run from inside the folder with just
    // the file name; the default path is run too, as a guard.
    let dir = TempDir::new().expect("tempdir");
    fs::write(
        dir.path().join("lib.py"),
        "def used():\n    return 1\n\ndef unused_fn():\n    return 2\n\ndef helper():\n    return 3\n\nused()\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("b.py"),
        "from lib import helper\n\ndef run():\n    return helper()\n\nrun()\n",
    )
    .unwrap();
    for extra in [&["--call-graph"][..], &[][..]] {
        let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .current_dir(dir.path())
            .args(["dead", "lib.py", "-f", "json"])
            .args(extra)
            .output()
            .expect("tldr failed to run");
        assert!(output.status.success(), "{extra:?}: {output:?}");
        let v: Value = serde_json::from_slice(&output.stdout).expect("stdout should be JSON");
        assert_eq!(v["files_skipped"], 0, "{extra:?}: {v}");
        assert_eq!(v["functions_analyzed"], 3, "{extra:?}: {v}");
        assert!(listed(&v, "unused_fn"), "{extra:?}: {v}");
        if !extra.is_empty() {
            // the graph keys the bare file name the same way as the module list
            assert!(!listed(&v, "helper"), "called from b.py: {v}");
        }
    }
}

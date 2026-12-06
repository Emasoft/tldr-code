//! search-callgraph-scope-v1 (TRDD-W1K1JKFY)
//!
//! `tldr search` builds the call graph of ONE language (the one detected for the
//! directory, or `--lang`) and used to hand its callers/callees to EVERY card,
//! with a name-only fallback: in an all-languages `--regex` search a TypeScript
//! card could show the callers of a same-named Python function, and the reverse.
//! Now a card gets callers/callees only if it is not a `module` card and its file
//! is one the call-graph scanner walks for that language. When no graph is built,
//! `search_mode` drops `+callgraph`.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// `tldr search ARGS... TARGET -k 100 -f json` WITH the call graph on.
fn search_json(args: &[&str], target: &Path) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().expect("utf-8 path"));
    a.extend_from_slice(&["-k", "100", "-f", "json"]);
    let out = Command::new(tldr_bin())
        .args(&a)
        .env_remove("TLDR_QUIET")
        .output()
        .expect("failed to execute tldr binary");
    assert_eq!(out.status.code(), Some(0), "exit code for {a:?}");
    serde_json::from_slice(&out.stdout).expect("stdout must be a JSON report")
}

fn write(root: &Path, file: &str, text: &str) {
    std::fs::write(root.join(file), text).expect("write fixture file");
}

const PY_SHARED: &str =
    "def shared_name():\n    return 1\n\ndef py_caller():\n    return shared_name()\n";
const TS_SHARED: &str = "export function shared_name(): number {\n  return 1;\n}\n\nexport function ts_caller(): number {\n  return shared_name();\n}\n";

/// Mixed project with a same-named function in a .py and a .ts file. The
/// dominant language (more files) decides which graph is built.
fn mixed_project(dominant_py: bool) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("project");
    std::fs::create_dir(&root).expect("mkdir project");
    write(&root, "a.py", PY_SHARED);
    write(&root, "b.ts", TS_SHARED);
    for i in 0..3 {
        if dominant_py {
            write(&root, &format!("pad{i}.py"), "def pad():\n    return 0\n");
        } else {
            write(
                &root,
                &format!("pad{i}.ts"),
                "export function pad(): number {\n  return 0;\n}\n",
            );
        }
    }
    (tmp, root)
}

/// The card named `shared_name` whose file ends with `suffix`.
fn shared_card<'a>(v: &'a serde_json::Value, suffix: &str) -> &'a serde_json::Value {
    v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .find(|r| {
            r["name"] == "shared_name" && r["file"].as_str().is_some_and(|f| f.ends_with(suffix))
        })
        .ok_or_else(|| format!("no shared_name card in *{suffix}: {v}"))
        .expect("shared_name card")
}

fn names(card: &serde_json::Value, field: &str) -> Vec<String> {
    card.get(field)
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .map(|s| s.as_str().expect("string").to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn typescript_card_does_not_get_python_callers() {
    let (_tmp, root) = mixed_project(true);
    let v = search_json(&["--regex", "shared_name"], &root);
    let py = shared_card(&v, "a.py");
    let ts = shared_card(&v, "b.ts");
    assert_eq!(names(py, "callers"), ["py_caller"], "python card: {v}");
    assert!(
        names(ts, "callers").is_empty(),
        "the .ts card must not show python callers: {v}"
    );
    assert!(
        names(ts, "callees").is_empty(),
        "the .ts card must not show python callees: {v}"
    );
    // b.ts holds two cards (shared_name, ts_caller): the report says they are not covered.
    assert!(
        names(&v, "warnings").contains(&String::from(
            "callers and callees cover python only; 2 cards in other languages have none"
        )),
        "report: {v}"
    );
}

#[test]
fn python_card_does_not_get_typescript_callers() {
    let (_tmp, root) = mixed_project(false);
    let v = search_json(&["--regex", "shared_name"], &root);
    let ts = shared_card(&v, "b.ts");
    let py = shared_card(&v, "a.py");
    assert_eq!(names(ts, "callers"), ["ts_caller"], "typescript card: {v}");
    assert!(
        names(py, "callers").is_empty(),
        "the .py card must not show typescript callers: {v}"
    );
    assert!(
        names(py, "callees").is_empty(),
        "the .py card must not show typescript callees: {v}"
    );
    assert!(
        names(&v, "warnings").contains(&String::from(
            "callers and callees cover typescript only; 2 cards in other languages have none"
        )),
        "report: {v}"
    );
}

#[test]
fn single_language_project_keeps_its_callers() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("project");
    std::fs::create_dir(&root).expect("mkdir project");
    write(&root, "a.py", PY_SHARED);
    let v = search_json(&["--regex", "shared_name"], &root);
    let py = shared_card(&v, "a.py");
    assert_eq!(names(py, "callers"), ["py_caller"], "report: {v}");
    assert!(
        v["search_mode"]
            .as_str()
            .is_some_and(|m| m.ends_with("+callgraph")),
        "report: {v}"
    );
    assert!(v.get("warnings").is_none(), "report: {v}");
}

#[test]
fn text_only_matches_build_no_graph_and_drop_callgraph_from_search_mode() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("project");
    std::fs::create_dir(&root).expect("mkdir project");
    write(&root, "a.py", PY_SHARED);
    write(&root, "notes.md", "# Notes\n\nNEEDLE-W1K here\n");
    let v = search_json(&["--regex", "NEEDLE-W1K"], &root);
    let results = v["results"].as_array().expect("results array");
    assert!(!results.is_empty(), "report: {v}");
    for r in results {
        assert!(names(r, "callers").is_empty(), "report: {v}");
        assert!(names(r, "callees").is_empty(), "report: {v}");
    }
    // No card qualifies, so no graph is built and the mode says so.
    assert!(
        !v["search_mode"]
            .as_str()
            .expect("search_mode")
            .contains("callgraph"),
        "report: {v}"
    );
    assert!(v.get("warnings").is_none(), "report: {v}");
}

#[test]
fn single_file_search_is_quiet_and_drops_callgraph_from_search_mode() {
    // The call-graph builder takes a folder, so a named file never has a graph:
    // the mode says so, and no warning is printed on every such search.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("project");
    std::fs::create_dir(&root).expect("mkdir project");
    write(&root, "a.py", PY_SHARED);
    let v = search_json(&["--regex", "shared_name"], &root.join("a.py"));
    assert!(v.get("warnings").is_none(), "report: {v}");
    assert!(
        !v["search_mode"]
            .as_str()
            .expect("search_mode")
            .contains("callgraph"),
        "report: {v}"
    );
}

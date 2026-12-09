//! cpp-structure-labels-v1 (TRDD-IR5UHAFK) — `structure` `definitions[]` kinds for C++
//! inline methods left wrong by TRDD-EVR9DZBA:
//!
//! (a) the first member with a body right after an access label of an export-macro
//!     class (`class API Widget : public Base { public: void Run() {..} .. };`) is
//!     misparsed as a `declaration` and gets no definition at all;
//! (b) the later members of that class (`Stop`), hoisted to top level by the misparse,
//!     are labelled `function`;
//! (c) an inline method of a plain C++ `struct` is labelled `function`.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<root>/<rel>`; return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// Run `tldr <args> --format json -q` and parse stdout as JSON.
fn run_json(args: &[&str]) -> Value {
    let out = tldr_cmd()
        .args(args)
        .args(["--format", "json", "-q"])
        .timeout(Duration::from_secs(120))
        .output()
        .expect("spawn tldr");
    assert!(
        out.status.success(),
        "tldr {:?} failed: stderr={}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("stdout is JSON")
}

/// `(name, kind)` rows of `structure` `definitions[]`.
fn definition_kinds(file: &str) -> Vec<(String, String)> {
    let v = run_json(&["structure", file]);
    v["files"][0]["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .map(|x| {
            (
                x["name"].as_str().unwrap().to_string(),
                x["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Kind of the first definition named `m` (bare, `X.m` or `X::m`).
fn kind_of(defs: &[(String, String)], m: &str) -> Option<String> {
    defs.iter()
        .find(|(n, _)| n == m || n.ends_with(&format!(".{m}")) || n.ends_with(&format!("::{m}")))
        .map(|(_, k)| k.clone())
}

/// The card shape of TRDD-EVR9DZBA: a body-first member right after `public:`, then a
/// second inline member, then a free function.
const MACRO_CLASS: &str = r#"class Base {};
class API Widget : public Base {
public:
    void Run() { Helper(); }
    void Stop() { Util(); }
};
int Helper() { return 1; }
int Util() { return 2; }
"#;

/// (a) `Widget::Run` must get a definition, labelled `method`.
#[test]
fn test_macro_class_body_first_member_after_access_label_is_method() {
    let d = TempDir::new().expect("tempdir");
    let file = put(d.path(), "a.cpp", MACRO_CLASS);
    let defs = definition_kinds(&file);
    assert_eq!(
        kind_of(&defs, "Run"),
        Some("method".to_string()),
        "definitions: {defs:?}"
    );
}

/// (b) `Widget::Stop`, hoisted to top level by the misparse, must be labelled `method`.
#[test]
fn test_macro_class_later_member_is_method() {
    let d = TempDir::new().expect("tempdir");
    let file = put(d.path(), "b.cpp", MACRO_CLASS);
    let defs = definition_kinds(&file);
    assert_eq!(
        kind_of(&defs, "Stop"),
        Some("method".to_string()),
        "definitions: {defs:?}"
    );
    // The free functions after the class stay functions.
    assert_eq!(kind_of(&defs, "Helper"), Some("function".to_string()));
    assert_eq!(kind_of(&defs, "Util"), Some("function".to_string()));
}

/// (c) an inline method of a plain C++ `struct` is a `method`, as for a plain `class`;
/// a free function in the same file stays a `function`.
#[test]
fn test_plain_struct_inline_method_is_method() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "c.cpp",
        r#"struct PS {
    void Do() { Helper(); }
};
class PC {
public:
    void Tick() { Helper(); }
};
int Helper() { return 1; }
"#,
    );
    let defs = definition_kinds(&file);
    let got: Vec<(&str, Option<String>)> = ["Do", "Tick", "Helper"]
        .iter()
        .map(|m| (*m, kind_of(&defs, m)))
        .collect();
    let want: Vec<(&str, Option<String>)> = vec![
        ("Do", Some("method".to_string())),
        ("Tick", Some("method".to_string())),
        ("Helper", Some("function".to_string())),
    ];
    assert_eq!(got, want, "definitions: {defs:?}");
}

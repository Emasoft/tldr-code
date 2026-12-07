//! cpp-export-macro-class-name-v2 (TRDD-Y5QF9M88) — C++ classes declared with an
//! export macro (`class TINYXML2_LIB XMLNode : public Base { .. };`).
//!
//! tree-sitter-cpp parses the macro as the class name and scatters the real name
//! and the base clause over a `function_definition` / `declaration` plus `ERROR`
//! nodes. v1 (TRDD-M5XFEKJT) fixed `extract` / `interface` / `inheritance` for the
//! plain single-base form; these tests pin what v1 left wrong:
//!
//! 1. `structure` `definitions[]` listed the class as a `function` and the macro as a `class`.
//! 2. `calls`: methods of the class were not registered (the misparse node was skipped).
//! 3. `class EXP A final : public B` and `template <class T> class EXP A : public B`
//!    were named after the last base, with the name and `final` as bases.
//! 4. `class EXP A : public B, public C` lost `C`; with a body it reported a stray base.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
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

/// `name -> bases` pairs of a class list (`extract` / `interface`: `classes[]`;
/// `inheritance`: `nodes[]`), sorted by name.
fn class_bases(list: &Value) -> Vec<(String, Vec<String>)> {
    let mut rows: Vec<(String, Vec<String>)> = list
        .as_array()
        .expect("class list")
        .iter()
        .map(|c| {
            let bases = c["bases"]
                .as_array()
                .map(|b| {
                    b.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            (c["name"].as_str().expect("name").to_string(), bases)
        })
        .collect();
    rows.sort();
    rows
}

fn expected(rows: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = rows
        .iter()
        .map(|(n, b)| (n.to_string(), b.iter().map(|x| x.to_string()).collect()))
        .collect();
    v.sort();
    v
}

/// The same class table must come out of `extract`, `interface` and `inheritance`.
fn assert_class_table(file: &str, want: &[(&str, &[&str])]) {
    let want = expected(want);
    let ex = run_json(&["extract", file]);
    assert_eq!(
        class_bases(&ex["classes"]),
        want,
        "extract: {}",
        ex["classes"]
    );
    let it = run_json(&["interface", file]);
    assert_eq!(
        class_bases(&it["classes"]),
        want,
        "interface: {}",
        it["classes"]
    );
    let inh = run_json(&["inheritance", file]);
    assert_eq!(
        class_bases(&inh["nodes"]),
        want,
        "inheritance: {}",
        inh["nodes"]
    );
}

/// Item 1: `structure` `definitions[]` names the class, not the macro, and not as a function.
#[test]
fn test_structure_definitions_name_macro_class_and_not_function() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "a.cpp",
        r#"class Base {};
class TINYXML2_LIB XMLNode : public Base {
public:
    void Visit();
};
struct EXP Rec : Base {
    int v;
};
"#,
    );
    let v = run_json(&["structure", &file]);
    let defs: Vec<(String, String)> = v["files"][0]["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .map(|x| {
            (
                x["name"].as_str().unwrap().to_string(),
                x["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = [("Base", "class"), ("XMLNode", "class"), ("Rec", "struct")]
        .iter()
        .map(|(n, k)| (n.to_string(), k.to_string()))
        .collect();
    assert_eq!(defs, want, "definitions: {}", v["files"][0]["definitions"]);
    let mut classes: Vec<&str> = v["files"][0]["classes"]
        .as_array()
        .expect("classes")
        .iter()
        .filter_map(|c| c.as_str())
        .collect();
    classes.sort_unstable();
    assert_eq!(classes, vec!["Base", "Rec", "XMLNode"]);
}

const CALLS_BODY: &str = r#"class Base {};
class CLASSDECL Widget : public Base {
public:
    void Stub();
    int Helper() { return Util(); }
    void Run() { Helper(); }
};
int Util() { return 1; }
void Widget::Stub() { Run(); }
void driver() { Widget w; w.Run(); }
"#;

fn call_edges(dir: &str) -> (Vec<String>, Vec<(String, String)>) {
    let v = run_json(&["calls", dir, "--lang", "cpp"]);
    let mut nodes: Vec<String> = v["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    nodes.sort();
    let mut edges: Vec<(String, String)> = v["edges"]
        .as_array()
        .expect("edges")
        .iter()
        .map(|e| {
            (
                e["src_func"].as_str().unwrap().to_string(),
                e["dst_func"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    edges.sort();
    (nodes, edges)
}

/// Item 2: the call graph registers the methods of an export-macro class under the
/// real class name, with the same nodes and edges as the same class without a macro.
#[test]
fn test_calls_register_methods_of_macro_class() {
    let with_macro = TempDir::new().expect("tempdir");
    put(
        with_macro.path(),
        "w.cpp",
        &CALLS_BODY.replace("CLASSDECL ", "API "),
    );
    let plain = TempDir::new().expect("tempdir");
    put(plain.path(), "w.cpp", &CALLS_BODY.replace("CLASSDECL ", ""));
    let (m_nodes, m_edges) = call_edges(&with_macro.path().display().to_string());
    let (p_nodes, p_edges) = call_edges(&plain.path().display().to_string());
    assert_eq!(m_nodes, p_nodes, "nodes with macro vs plain");
    assert_eq!(m_edges, p_edges, "edges with macro vs plain");
    assert!(
        m_edges.contains(&("Widget.Run".to_string(), "Widget.Helper".to_string())),
        "Widget.Run -> Widget.Helper missing: {:?}",
        m_edges
    );
    assert!(
        m_nodes.iter().all(|n| !n.contains("API")),
        "the export macro leaked into the graph: {:?}",
        m_nodes
    );
}

/// Item 2, the shape the plain-vs-macro comparison cannot cover: the FIRST member with a
/// body after `public:` is misparsed as a `declaration` over an `init_declarator`; its
/// calls must still land under `Widget.Run`. (Members after the first `}` are not
/// recoverable, so this fixture has a single in-class member.)
#[test]
fn test_calls_first_inline_method_of_macro_class() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "g.cpp",
        r#"class Base {};
class API Widget : public Base {
public:
    void Run() { Helper(); }
};
int Helper() { return 1; }
void driver() { Widget w; w.Run(); }
"#,
    );
    let (nodes, edges) = call_edges(&d.path().display().to_string());
    assert_eq!(
        edges,
        vec![
            ("Widget.Run".to_string(), "Helper".to_string()),
            ("driver".to_string(), "Widget.Run".to_string()),
        ],
        "nodes: {:?}",
        nodes
    );
}
/// Item 3: `final` after the name and a leading `template <..>` keep the real name.
#[test]
fn test_final_and_template_macro_classes_keep_real_name_and_base() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "f.cpp",
        r#"class Base {};
class EXP A final : public Base {};
class EXP A2 final : public Base {
public:
    int x;
};
template <class T> class EXP TA : public Base {
public:
    int y;
};
class EXP G final {
    int w;
};
"#,
    );
    assert_class_table(
        &file,
        &[
            ("Base", &[]),
            ("A", &["Base"]),
            ("A2", &["Base"]),
            ("TA", &["Base"]),
            ("G", &[]),
        ],
    );
}

/// Item 4: every base of a multi-base macro class is kept, and no body token becomes a base.
#[test]
fn test_multi_base_macro_classes_keep_all_bases_and_no_body_token() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "m.cpp",
        r#"class B {};
class C {};
class D {};
class EXP A : public B, public C {
};
class EXP C2 : public B, public D {
    int x;
};
template <class T> class EXP TA : public B, public C {
public:
    void f();
};
"#,
    );
    assert_class_table(
        &file,
        &[
            ("B", &[]),
            ("C", &[]),
            ("D", &[]),
            ("A", &["B", "C"]),
            ("C2", &["B", "D"]),
            ("TA", &["B", "C"]),
        ],
    );
}

/// Qualified (`ns::Bar`) and templated (`Foo<T>`) bases of macro classes arrive as
/// differently shaped declarator nodes; the argument `T` must not become a base.
#[test]
fn test_qualified_and_template_bases_of_macro_classes() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "q.cpp",
        r#"class Foo {};
class EXP A : public Foo<T>, public ns::Bar {
    int x;
};
class EXP S : public Foo<T> {
    int y;
};
class EXP W : public ns::Bar {
    int z;
};
"#,
    );
    assert_class_table(
        &file,
        &[
            ("Foo", &[]),
            ("A", &["Foo", "Bar"]),
            ("S", &["Foo"]),
            ("W", &["Bar"]),
        ],
    );
}
/// Control (no macro anywhere): must keep passing before and after the fix.
#[test]
fn test_control_plain_classes_are_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "p.cpp",
        r#"class B {};
class C {};
class A final : public B {
public:
    int x;
};
class M : public B, public C {
    int y;
};
template <class T> class TA : public B {
public:
    int z;
};
"#,
    );
    // `interface` reports no bases for plain classes (pre-existing, out of scope here),
    // so the control checks bases through `extract` / `inheritance` only.
    let want = expected(&[
        ("B", &[]),
        ("C", &[]),
        ("A", &["B"]),
        ("M", &["B", "C"]),
        ("TA", &["B"]),
    ]);
    let ex = run_json(&["extract", &file]);
    assert_eq!(
        class_bases(&ex["classes"]),
        want,
        "extract: {}",
        ex["classes"]
    );
    let inh = run_json(&["inheritance", &file]);
    assert_eq!(
        class_bases(&inh["nodes"]),
        want,
        "inheritance: {}",
        inh["nodes"]
    );
    let it = run_json(&["interface", &file]);
    let names: Vec<String> = class_bases(&it["classes"])
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        names,
        vec!["A", "B", "C", "M", "TA"],
        "interface: {}",
        it["classes"]
    );
    let v = run_json(&["structure", &file]);
    let kinds: Vec<(&str, &str)> = v["files"][0]["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .map(|x| (x["name"].as_str().unwrap(), x["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("B", "class"),
            ("C", "class"),
            ("A", "class"),
            ("M", "class"),
            ("TA", "class")
        ]
    );
}

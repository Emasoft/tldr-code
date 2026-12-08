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

// ---------------------------------------------------------------------------
// search-callgraph-scope-v1 (TRDD-YH1U942P): call resolution (Step 10 of the
// call-graph builder) is narrowed to the files that can change a result card's
// callers or callees. `TLDR_CALLGRAPH_FULL=1` resolves every file; it is the
// reference the narrowed build must equal. `TLDR_CALLGRAPH_MAX_FILES` bounds the
// narrowed set: above it the graph is skipped and the report says so.
// ---------------------------------------------------------------------------

use std::collections::BTreeMap;

/// One card's `(callers, callees)`, keyed by `(name, file, first line)`.
type Cards = BTreeMap<(String, String, u64), (Vec<String>, Vec<String>)>;

/// `tldr search ARGS... TARGET -k 100 -f json` with extra env vars; the two scope
/// vars are cleared first so the ambient environment cannot change a run.
fn search_env(args: &[&str], target: &Path, envs: &[(&str, &str)]) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().expect("utf-8 path"));
    a.extend_from_slice(&["-k", "100", "-f", "json"]);
    let mut cmd = Command::new(tldr_bin());
    cmd.args(&a)
        .env_remove("TLDR_QUIET")
        .env_remove("TLDR_CALLGRAPH_FULL")
        .env_remove("TLDR_CALLGRAPH_MAX_FILES");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("failed to execute tldr binary");
    assert_eq!(out.status.code(), Some(0), "exit code for {a:?} {envs:?}");
    serde_json::from_slice(&out.stdout).expect("stdout must be a JSON report")
}

fn cards_of(v: &serde_json::Value) -> Cards {
    v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|r| {
            (
                (
                    r["name"].as_str().expect("name").to_string(),
                    r["file"].as_str().expect("file").to_string(),
                    r["line_range"][0].as_u64().expect("first line"),
                ),
                (names(r, "callers"), names(r, "callees")),
            )
        })
        .collect()
}

/// Run the search narrowed (default) and full (`TLDR_CALLGRAPH_FULL=1`); fail if any
/// card's callers or callees differ. Returns the FULL cards so the caller can
/// check the comparison is not empty.
fn assert_narrowed_equals_full(args: &[&str], root: &Path) -> Cards {
    let narrowed = search_env(args, root, &[]);
    let full = search_env(args, root, &[("TLDR_CALLGRAPH_FULL", "1")]);
    for v in [&narrowed, &full] {
        assert!(
            v["search_mode"]
                .as_str()
                .is_some_and(|m| m.ends_with("+callgraph")),
            "call graph must be on: {v}"
        );
        assert!(v.get("warnings").is_none(), "no warning expected: {v}");
    }
    let (n, f) = (cards_of(&narrowed), cards_of(&full));
    assert!(!f.is_empty(), "no result cards: {full}");
    let differing: Vec<String> = f
        .iter()
        .filter(|(key, val)| n.get(*key) != Some(*val))
        .map(|(key, val)| format!("{key:?}: full {val:?} vs narrowed {:?}", n.get(key)))
        .collect();
    assert!(
        differing.is_empty() && n.len() == f.len(),
        "narrowed call resolution changed callers/callees:\n{}",
        differing.join("\n")
    );
    f
}

/// The FULL graph gives `card` (name, file suffix) the caller `caller`: the
/// comparison above would be vacuous for that case if both sides were empty.
fn assert_full_has_caller(full: &Cards, name: &str, file_suffix: &str, caller: &str) {
    let hit = full.iter().any(|((n, f, _), (callers, _))| {
        n == name && f.ends_with(file_suffix) && callers.iter().any(|c| c == caller)
    });
    assert!(
        hit,
        "full graph: {name} in *{file_suffix} has no caller {caller}: {full:?}"
    );
}

/// Same for a callee of `card`.
fn assert_full_has_callee(full: &Cards, name: &str, file_suffix: &str, callee: &str) {
    let hit = full.iter().any(|((n, f, _), (_, callees))| {
        n == name && f.ends_with(file_suffix) && callees.iter().any(|c| c == callee)
    });
    assert!(
        hit,
        "full graph: {name} in *{file_suffix} has no callee {callee}: {full:?}"
    );
}

fn write_all(root: &Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir fixture dir");
        }
        std::fs::write(path, text).expect("write fixture file");
    }
}

/// Inheritance, constructors, `super().__init__`, a module alias, a name alias, a
/// re-export through a package `__init__`, and two functions named `compute`.
const PY_GATE: &[(&str, &str)] = &[
    (
        "base.py",
        "class Base:\n    def __init__(self):\n        self.v = 1\n\n    def describe(self):\n        return self.v\n\n    def shared(self):\n        return self.describe()\n",
    ),
    (
        "child.py",
        "from base import Base\n\n\nclass Child(Base):\n    def __init__(self):\n        super().__init__()\n\n    def run(self):\n        return self.describe()\n\n    def other(self):\n        return self.shared()\n",
    ),
    (
        "util.py",
        "def helper():\n    return 1\n\n\ndef compute():\n    return helper()\n",
    ),
    (
        "other.py",
        "def compute():\n    return 2\n\n\ndef compute_twin():\n    return compute()\n",
    ),
    (
        "pkg/__init__.py",
        "from .impl import impl_fn as renamed_fn\nfrom .impl import impl_two\n",
    ),
    (
        "pkg/impl.py",
        "def impl_fn():\n    return 3\n\n\ndef impl_two():\n    return 4\n",
    ),
    (
        "user_alias.py",
        "from util import compute as c2\n\n\ndef via_alias():\n    return c2()\n",
    ),
    (
        "user_mod.py",
        "import util\n\n\ndef via_module():\n    return util.compute()\n",
    ),
    (
        "user_reexport.py",
        "from pkg import renamed_fn, impl_two\n\n\ndef via_reexport():\n    return renamed_fn() + impl_two()\n",
    ),
    (
        "user_pkg_mod.py",
        "import pkg.impl\nfrom pkg.impl import impl_fn as direct_alias\n\n\ndef via_pkg_mod():\n    return pkg.impl.impl_fn() + direct_alias()\n",
    ),
    (
        "user_ctor.py",
        "from base import Base\nfrom child import Child\n\n\ndef make_base():\n    b = Base()\n    return b.describe()\n\n\ndef make_child() -> Child:\n    c: Child = Child()\n    c.run()\n    return c\n\n\ndef direct():\n    return Child().run()\n",
    ),
    ("noise_a.py", "def noise_a():\n    return len([1])\n"),
    ("noise_b.py", "def noise_b():\n    return sorted([2])\n"),
    ("noise_c.py", "def noise_c():\n    return 0\n"),
];

/// A package `__init__.py` that holds code (not a pure re-export file) and re-exports
/// by absolute import. The HEAD builder resolves no caller through a package
/// re-export (`user2.py` stays without edges in the full graph, so it cannot differ);
/// it does resolve the call written inside the `__init__.py` itself.
const PY_GATE_PKG2: &[(&str, &str)] = &[
    (
        "pkg2/__init__.py",
        "from pkg2.impl import impl_a, impl_b as renamed_b\n\nVERSION = 1\n\n\ndef helper_in_init():\n    return impl_a()\n",
    ),
    (
        "pkg2/impl.py",
        "def impl_a():\n    return 1\n\n\ndef impl_b():\n    return 2\n",
    ),
    (
        "user2.py",
        "from pkg2 import impl_a, renamed_b\n\n\ndef via_a():\n    return impl_a()\n\n\ndef via_b():\n    return renamed_b()\n",
    ),
];

const PY_GATE_NEEDLE: &str = r"(class (Base|Child)\b|def (compute|impl_fn|impl_two|describe|run|shared|make_base|make_child|direct)\b)";

fn gate_project(files: &[(&str, &str)]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("project");
    std::fs::create_dir(&root).expect("mkdir project");
    write_all(&root, files);
    (tmp, root)
}

#[test]
fn narrowed_python_callers_equal_the_full_graph() {
    // Expected: green on HEAD (both runs are the full graph there) and green after
    // the change. Red only if narrowing drops or adds a caller or callee.
    let (_tmp, root) = gate_project(&[PY_GATE, PY_GATE_PKG2].concat());
    let needle = PY_GATE_NEEDLE.replace("shared|", "shared|impl_a|impl_b|");
    let full = assert_narrowed_equals_full(&["--regex", &needle, "--lang", "python"], &root);
    // Not vacuous: the reference has callers that live in files without a result
    // (a name alias, a module attribute, a package-module alias), two same-named
    // functions, a caller inside a package `__init__.py` that also holds code, and
    // callees through a constructor and inheritance.
    assert_full_has_caller(&full, "compute", "util.py", "via_alias");
    assert_full_has_caller(&full, "compute", "util.py", "via_module");
    assert_full_has_caller(&full, "compute", "other.py", "compute_twin");
    assert_full_has_caller(&full, "impl_fn", "impl.py", "via_pkg_mod");
    assert_full_has_caller(&full, "impl_a", "impl.py", "helper_in_init");
    assert_full_has_callee(&full, "make_child", "user_ctor.py", "Child.run");
    assert_full_has_callee(&full, "make_base", "user_ctor.py", "Base.describe");
}

const GO_GATE: &[(&str, &str)] = &[
    ("go.mod", "module example.com/gate\n\ngo 1.21\n"),
    (
        "shape.go",
        "package main\n\ntype Shape interface {\n\tArea() int\n}\n\ntype Square struct{ s int }\n\nfunc (q Square) Area() int { return scale(q.s * q.s) }\n\ntype Circle struct{ r int }\n\nfunc (c Circle) Area() int { return scale(3 * c.r * c.r) }\n\nfunc scale(n int) int { return n * 2 }\n",
    ),
    (
        "use.go",
        "package main\n\nfunc total(shapes []Shape) int {\n\tt := 0\n\tfor _, s := range shapes {\n\t\tt += s.Area()\n\t}\n\treturn t + scale(1)\n}\n\nfunc direct() int {\n\tq := Square{s: 2}\n\treturn q.Area() + scale(2)\n}\n",
    ),
    ("third.go", "package main\n\nfunc third() int { return scale(3) }\n"),
    (
        "noise.go",
        "package main\n\nfunc noise() int { return len(\"x\") }\n",
    ),
];

#[test]
fn narrowed_go_interface_callers_equal_the_full_graph() {
    let (_tmp, root) = gate_project(GO_GATE);
    let full = assert_narrowed_equals_full(
        &[
            "--regex",
            r"func (\(\w+ \w+\) )?(Area|scale|total|direct)\b",
            "--lang",
            "go",
        ],
        &root,
    );
    // `third` lives in a file with no result card; `total` reaches `Circle.Area`
    // through the `Shape` interface.
    assert_full_has_caller(&full, "scale", "shape.go", "third");
    assert_full_has_callee(&full, "total", "use.go", "Circle.Area");
}

const TS_GATE: &[(&str, &str)] = &[
    (
        "lib.ts",
        "export function target(): number {\n  return 1;\n}\n\nexport default function dflt(): number {\n  return 2;\n}\n",
    ),
    ("index.ts", "export { target as tgt } from \"./lib\";\n"),
    (
        "use_reexport.ts",
        "import { tgt } from \"./index\";\n\nexport function viaReexport(): number {\n  return tgt();\n}\n",
    ),
    (
        "use_default.ts",
        "import anything from \"./lib\";\n\nexport function viaDefault(): number {\n  return anything();\n}\n",
    ),
    (
        "use_ns.ts",
        "import * as lib from \"./lib\";\n\nexport function viaNs(): number {\n  return lib.target();\n}\n",
    ),
    (
        "noise.ts",
        "export function noise(): number {\n  return 0;\n}\n",
    ),
];

/// A default import renamed at the importer, with a `.js` extension in the module path
/// (TypeScript ESM style): the last token of `./lib3.js` is `js`, not `lib3`.
const TS_GATE_JS: &[(&str, &str)] = &[
    (
        "lib3.ts",
        "export default function dj(): number {\n  return 1;\n}\n",
    ),
    (
        "use3.ts",
        "import anyname from \"./lib3.js\";\n\nexport function viaJs(): number {\n  return anyname();\n}\n",
    ),
];

#[test]
fn narrowed_typescript_reexport_and_default_callers_equal_the_full_graph() {
    let (_tmp, root) = gate_project(&[TS_GATE, TS_GATE_JS].concat());
    let full = assert_narrowed_equals_full(
        &[
            "--regex",
            r"function (target|dflt|dj)\b",
            "--lang",
            "typescript",
        ],
        &root,
    );
    // A namespace import and two renamed default imports (one through `./lib3.js`),
    // all from files with no result.
    assert_full_has_caller(&full, "target", "lib.ts", "viaNs");
    assert_full_has_caller(&full, "dflt", "lib.ts", "viaDefault");
    assert_full_has_caller(&full, "dj", "lib3.ts", "viaJs");
}

#[test]
fn call_graph_above_the_file_cap_is_skipped_with_a_warning() {
    // Expected: RED on HEAD (no cap: the graph is built and no warning is added);
    // green after the change.
    let (_tmp, root) = gate_project(PY_GATE);
    let v = search_env(
        &["--regex", PY_GATE_NEEDLE, "--lang", "python"],
        &root,
        &[("TLDR_CALLGRAPH_MAX_FILES", "1")],
    );
    let warnings = names(&v, "warnings");
    let skipped: Vec<&String> = warnings
        .iter()
        .filter(|w| w.starts_with("call graph skipped: "))
        .collect();
    assert_eq!(skipped.len(), 1, "one skip warning expected: {v}");
    assert!(
        skipped[0].contains("TLDR_CALLGRAPH_MAX_FILES"),
        "{}",
        skipped[0]
    );
    assert!(
        !v["search_mode"]
            .as_str()
            .expect("search_mode")
            .contains("callgraph"),
        "mode must drop +callgraph: {v}"
    );
    for (_, (callers, callees)) in cards_of(&v) {
        assert!(
            callers.is_empty() && callees.is_empty(),
            "cards stay bare: {v}"
        );
    }
}

#[test]
fn the_narrowed_set_leaves_out_unrelated_files() {
    // Expected: RED on HEAD (no skip warning to read the count from).
    // Kept in its original form. With a cap of 1 the early path now answers with
    // "2 or more files", which no longer measures the narrowing: the exact-count test
    // below (`a_skip_the_early_bound_cannot_see_keeps_the_exact_count`) does.
    let (_tmp, root) = gate_project(PY_GATE);
    let total_py = PY_GATE.iter().filter(|(p, _)| p.ends_with(".py")).count();
    let v = search_env(
        &["--regex", PY_GATE_NEEDLE, "--lang", "python"],
        &root,
        &[("TLDR_CALLGRAPH_MAX_FILES", "1")],
    );
    // ubs:ignore - test failure path: the panic message is the assertion text.
    let warning = names(&v, "warnings")
        .into_iter()
        .find(|w| w.starts_with("call graph skipped: "))
        .unwrap_or_else(|| panic!("no skip warning: {v}"));
    // ubs:ignore - test failure path: the panic message is the assertion text.
    let needed: usize = warning["call graph skipped: ".len()..]
        .split_whitespace()
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no file count in: {warning}"));
    // The three noise files name no result and define none.
    assert!(
        needed + 3 <= total_py,
        "{needed} of {total_py} files needed: {warning}"
    );
}

#[test]
fn a_cap_above_the_needed_set_builds_the_graph_and_adds_no_warning() {
    let (_tmp, root) = gate_project(PY_GATE);
    let v = search_env(
        &["--regex", PY_GATE_NEEDLE, "--lang", "python"],
        &root,
        &[("TLDR_CALLGRAPH_MAX_FILES", "100")],
    );
    assert!(v.get("warnings").is_none(), "report: {v}");
    assert!(
        v["search_mode"]
            .as_str()
            .is_some_and(|m| m.ends_with("+callgraph")),
        "report: {v}"
    );
}

#[test]
fn a_cap_the_needed_files_already_exceed_skips_before_the_whole_parse() {
    // Expected: RED on HEAD (it parses and indexes every file, then counts them all and
    // writes the exact count, never "N or more"); green after the change: the
    // names-only lower bound is already above the cap, so the build stops there and
    // the warning says the count is a lower bound.
    let (_tmp, root) = gate_project(PY_GATE);
    let v = search_env(
        &["--regex", PY_GATE_NEEDLE, "--lang", "python"],
        &root,
        &[("TLDR_CALLGRAPH_MAX_FILES", "1")],
    );
    let skipped: Vec<String> = names(&v, "warnings")
        .into_iter()
        .filter(|w| w.starts_with("call graph skipped: "))
        .collect();
    assert_eq!(skipped.len(), 1, "one skip warning expected: {v}");
    assert!(
        skipped[0].starts_with(
            "call graph skipped: 2 or more files need call resolution (of 14 scanned)"
        ),
        "{}",
        skipped[0]
    );
    assert!(
        !v["search_mode"]
            .as_str()
            .expect("search_mode")
            .contains("callgraph"),
        "mode must drop +callgraph: {v}"
    );
    for (_, (callers, callees)) in cards_of(&v) {
        assert!(
            callers.is_empty() && callees.is_empty(),
            "cards stay bare: {v}"
        );
    }
}

/// A result in `base.py`; three importers name only its class `Base`, never `describe`.
const CLASS_ONLY_GATE: &[(&str, &str)] = &[
    (
        "base.py",
        "class Base:\n    def describe(self):\n        return 1\n",
    ),
    (
        "use1.py",
        "from base import Base\n\n\ndef u1():\n    return Base()\n",
    ),
    (
        "use2.py",
        "from base import Base\n\n\ndef u2():\n    return Base()\n",
    ),
    (
        "use3.py",
        "from base import Base\n\n\ndef u3():\n    return Base()\n",
    ),
    ("pad1.py", "def pad1():\n    return 0\n"),
    ("pad2.py", "def pad2():\n    return 0\n"),
];

#[test]
fn a_skip_the_early_bound_cannot_see_keeps_the_exact_count() {
    // Names alone put only `base.py` in the lower bound (1 file, under the cap of 2),
    // so the parse is not stopped; the full selection also follows the class name and
    // needs 4 of the 6 files (the two pads are left out: a vacuous narrowing would say
    // 6), and its warning carries the exact count, not "or more".
    let (_tmp, root) = gate_project(CLASS_ONLY_GATE);
    let v = search_env(
        &["--regex", r"def describe\b", "--lang", "python"],
        &root,
        &[("TLDR_CALLGRAPH_MAX_FILES", "2")],
    );
    let skipped: Vec<String> = names(&v, "warnings")
        .into_iter()
        .filter(|w| w.starts_with("call graph skipped: "))
        .collect();
    assert_eq!(skipped.len(), 1, "one skip warning expected: {v}");
    assert!(
        skipped[0].starts_with("call graph skipped: 4 files need call resolution (of 6 scanned)"),
        "{}",
        skipped[0]
    );
    assert!(!skipped[0].contains("or more"), "{}", skipped[0]);
}

/// Warnings the focused builder puts on the IR for a project with an unreadable file
/// (invalid UTF-8), with the cap `max_files`.
fn focused_ir_warnings(root: &Path, max_files: usize) -> Vec<String> {
    use tldr_core::callgraph::builder_v2::{build_project_call_graph_v2, BuildConfig};
    use tldr_core::callgraph::CallGraphFocus;
    let focus = CallGraphFocus {
        files: [PathBuf::from("base.py")].into_iter().collect(),
        names: ["describe".to_string()].into_iter().collect(),
        max_files,
    };
    let config = BuildConfig {
        language: "python".to_string(),
        respect_ignore: true,
        focus: Some(focus),
        ..Default::default()
    };
    // ubs:ignore - test helper: a failed build fails the test.
    build_project_call_graph_v2(root, config)
        .expect("focused build")
        .warnings
}

#[test]
fn an_early_skip_keeps_the_unreadable_file_warnings() {
    // Expected: RED before the fix (the early return left `ir.warnings` empty of the
    // file warnings that every other outcome of the same build carries).
    let files: &[(&str, &str)] = &[
        ("base.py", "def describe():\n    return 1\n"),
        ("u1.py", "def u1(b):\n    return b.describe()\n"),
        ("u2.py", "def u2(b):\n    return b.describe()\n"),
        ("u3.py", "def u3(b):\n    return b.describe()\n"),
        ("pad1.py", "def pad1():\n    return 0\n"),
        ("pad2.py", "def pad2():\n    return 0\n"),
    ];
    let (_tmp, root) = gate_project(files);
    std::fs::write(root.join("bad.py"), b"def bad():\n    return \"\xff\"\n")
        .expect("write unreadable fixture");
    let bad = |w: &&String| w.contains("bad.py");
    // Reference: the cap is above the project, so every file is parsed.
    let full = focused_ir_warnings(&root, 100);
    let full_bad: Vec<&String> = full.iter().filter(bad).collect();
    assert_eq!(
        full_bad.len(),
        1,
        "the full build must report bad.py: {full:?}"
    );
    // The cap of 1 is exceeded by base.py, u1, u2 and u3 (the lower bound is 4), so the
    // build stops early; it must still report the same unreadable file, once.
    let early = focused_ir_warnings(&root, 1);
    assert!(
        early.iter().any(|w| w.starts_with("call graph skipped: ")),
        "an early skip expected: {early:?}"
    );
    let early_bad: Vec<&String> = early.iter().filter(bad).collect();
    assert_eq!(early_bad, full_bad, "early: {early:?}");
}

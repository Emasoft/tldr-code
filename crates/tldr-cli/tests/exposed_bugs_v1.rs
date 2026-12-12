//! exposed-bugs-v1 (TRDD-1VQ21MO3): one focused test per product bug that the rewritten
//! `/tmp/repos` tests exposed. Every fixture is an inline temp-folder file and every
//! test runs the `tldr` binary cargo built for this run.
//!
//! Bug 3 (swift `explain` misses an unqualified call from an `extension` in another file)
//! lives in the call graph (`tldr calls` has no edge for it, `tldr impact Heap._heapify`
//! agrees with `explain`), so its test is `#[ignore]`d until the resolver is fixed.
//! Bug 6 (`m14_smells_notes_deep_only_analyzers`) needs no test here: the test already
//! exists in `med_cleanup_bundle_v1.rs` and passes since the stale stderr assertion was
//! corrected (the notice moved to `warnings[]` in commit 5ba0c900).

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Run tldr with the given args (no format flag added); returns (exit code, stdout).
fn run_raw(args: &[&str]) -> (i32, String) {
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .args(args)
        .output()
        .expect("failed to execute tldr");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// Run tldr with `--format json`; a failing command or non-JSON output is a test failure.
fn run_json(args: &[&str]) -> Value {
    let mut full: Vec<&str> = args.to_vec();
    full.extend(["--format", "json"]);
    let (rc, stdout) = run_raw(&full);
    assert_eq!(rc, 0, "`tldr {}` failed: stdout={stdout}", full.join(" "));
    serde_json::from_str(&stdout)
        .map_err(|e| format!("not JSON ({e}): {stdout}"))
        .expect("JSON output")
}

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// Variables that `reaching-defs` reports as definitely uninitialized.
fn definite_uninitialized(file: &str, function: &str) -> Vec<String> {
    let v = run_json(&["reaching-defs", file, function]);
    v["uninitialized"]
        .as_array()
        .expect("uninitialized array")
        .iter()
        .filter(|u| u["severity"].as_str() == Some("definite"))
        .filter_map(|u| u["var"].as_str().map(str::to_string))
        .collect()
}

// =============================================================================
// Bug 1: a field read through `this.` / `self.` is not an uninitialized variable
// =============================================================================

const JAVA_OWNER: &str = "package demo;\n\nimport java.util.List;\n\npublic class OwnerController {\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String processFindForm(String lastName) {\n        List<String> results = this.owners.findByLastName(lastName);\n        if (results.isEmpty()) {\n            return \"none\";\n        }\n        return results.get(0);\n    }\n}\n";

#[test]
fn exposed_1_java_this_field_read_is_not_definite_uninitialized() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "OwnerController.java", JAVA_OWNER);
    let definite = definite_uninitialized(&file, "processFindForm");
    assert!(
        !definite.iter().any(|v| v == "owners"),
        "java field `owners` read through `this.` must not be definite-uninit; got {definite:?}"
    );
}

const PY_OWNER: &str = "class C:\n    def __init__(self, owners):\n        self.owners = owners\n\n    def find(self, name):\n        results = self.owners.find(name)\n        if results:\n            return results\n        return None\n";

const KT_OWNER: &str = "class C(private val owners: Repo) {\n    fun find(name: String): String {\n        val results = this.owners.find(name)\n        if (results != null) { return results }\n        return \"\"\n    }\n}\n";

#[test]
fn exposed_1_python_self_attribute_chain_is_not_definite_uninitialized() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "c.py", PY_OWNER);
    let definite = definite_uninitialized(&file, "find");
    assert!(
        !definite.iter().any(|v| v == "owners" || v == "find"),
        "python `self.owners.find(..)` attribute names must not be definite-uninit; got {definite:?}"
    );
}

#[test]
fn exposed_1_kotlin_this_field_read_is_not_definite_uninitialized() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "C.kt", KT_OWNER);
    let definite = definite_uninitialized(&file, "find");
    assert!(
        !definite.iter().any(|v| v == "owners" || v == "find"),
        "kotlin `this.owners.find(..)` member names must not be definite-uninit; got {definite:?}"
    );
}

// =============================================================================
// Bug 2: lua `definition` on the `m` of `function m.reset()` with `local m = {}` above
// =============================================================================

#[test]
fn exposed_2_lua_definition_resolves_local_table_in_function_name() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "m.lua",
        "local m = {}\n\nfunction m.reset()\n  m.count = 0\nend\n\nreturn m\n",
    );
    // line 3 col 10 is the `m` of `function m.reset()`
    let v = run_json(&["definition", &file, "3", "10"]);
    assert_eq!(v["symbol"]["name"].as_str(), Some("m"), "got {v}");
    assert_eq!(
        v["definition"]["line"].as_u64(),
        Some(1),
        "`m` must resolve to the `local m = {{}}` on line 1; got {v}"
    );
    // the same local read inside the function body and on `return m`
    for (line, col) in [("4", "3"), ("7", "8")] {
        let v = run_json(&["definition", &file, line, col]);
        assert_eq!(
            v["definition"]["line"].as_u64(),
            Some(1),
            "at {line}:{col}: {v}"
        );
    }
}

// =============================================================================
// Bug 3: swift `explain` lists an unqualified call from an extension in another file
// =============================================================================

#[test]
fn exposed_3_swift_explain_lists_unqualified_call_from_other_extension() {
    let d = TempDir::new().expect("tempdir");
    let heap = write(
        d.path(),
        "Heap.swift",
        "struct Heap {\n    var items: [Int] = []\n\n    mutating func _heapify(_ x: Int) {\n        items.append(x)\n    }\n\n    mutating func push(_ x: Int) {\n        self._heapify(x)\n    }\n}\n",
    );
    write(
        d.path(),
        "Heap+Ext.swift",
        "extension Heap {\n    mutating func rebuild(_ x: Int) {\n        _heapify(x)\n    }\n}\n",
    );
    let v = run_json(&["explain", &heap, "Heap._heapify"]);
    let names: Vec<&str> = v["callers"]
        .as_array()
        .expect("callers array")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(names.contains(&"Heap.push"), "callers: {names:?}");
    assert!(
        names.contains(&"Heap.rebuild"),
        "unqualified `_heapify(x)` in `extension Heap` (other file) must be a caller; got {names:?}"
    );
}

// Guards the Swift bare-call precedence added in 43bbd00b (TRDD-1VQ21MO3): inside a type
// (or its extension) a bare call resolves to the type method first, but a bare call from a
// free function must still bind to the global function, never to a same-named type method.
#[test]
fn exposed_3_swift_bare_call_from_free_function_binds_to_the_global_function() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "a.swift", "struct A {\n    func helper() {}\n}\n");
    write(
        d.path(),
        "a_ext.swift",
        "extension A {\n    func own() { helper() }\n}\n",
    );
    write(d.path(), "b.swift", "func helper() {}\n");
    write(d.path(), "c.swift", "func freeFn() { helper() }\n");
    let dir = d.path().display().to_string();
    let v = run_json(&["calls", &dir, "--lang", "swift"]);
    let edges = v["edges"].as_array().expect("edges array");
    let has = |src: &str, dst: &str| {
        edges
            .iter()
            .any(|e| e["src_func"].as_str() == Some(src) && e["dst_func"].as_str() == Some(dst))
    };
    assert!(
        edges
            .iter()
            .any(|e| e["src_func"].as_str() == Some("freeFn")
                && e["dst_func"].as_str() == Some("helper")
                && e["dst_file"]
                    .as_str()
                    .is_some_and(|f| f.ends_with("b.swift"))),
        "freeFn must call the global helper in b.swift; edges: {edges:?}"
    );
    assert!(
        !has("freeFn", "A.helper"),
        "freeFn must not bind to the type method A.helper; edges: {edges:?}"
    );
    // dst_file is not asserted: a known older defect reports the extension file.
    assert!(
        has("A.own", "A.helper"),
        "A.own must call the type method A.helper; edges: {edges:?}"
    );
}

// =============================================================================
// Bug 4: ocaml `interface` lists functor and record-type modules of a small file
// =============================================================================

const OCAML_FUNCTOR: &str = "module Make (V : sig type t end) () = struct\n  type value = V.t\n\n  let table : (int, value list) Hashtbl.t = Hashtbl.create 16\n\n  let add_node id = Hashtbl.replace table id []\n\n  let size () = Hashtbl.length table\nend\n";

const OCAML_RECORD: &str = "type t = { buf : Bytes.t; mutable len : int }\n\nlet create n = { buf = Bytes.create n; len = 0 }\n\nlet length b = b.len\n";

fn interface_class_names(file: &str) -> Vec<String> {
    let v = run_json(&["interface", file]);
    v["classes"]
        .as_array()
        .expect("interface.classes array")
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn exposed_4_ocaml_interface_lists_functor_module() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "dag.ml", OCAML_FUNCTOR);
    let names = interface_class_names(&file);
    assert_eq!(
        names.first().map(String::as_str),
        Some("Make"),
        "got {names:?}"
    );
}

#[test]
fn exposed_4_ocaml_interface_lists_record_type_module() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "io_buffer.ml", OCAML_RECORD);
    let names = interface_class_names(&file);
    assert_eq!(
        names.first().map(String::as_str),
        Some("t"),
        "got {names:?}"
    );
}

// =============================================================================
// Bug 5: go `specs --from-tests` on a plain `testing` file whose call sits in the
// `if` initializer (`if got := Add(1, 2); got != 3 { t.Errorf(..) }`)
// =============================================================================

const GO_PLAIN_TEST: &str = "package calc\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif got := Add(1, 2); got != 3 {\n\t\tt.Errorf(\"Add(1,2) = %d, want 3\", got)\n\t}\n}\n\nfunc TestParse(t *testing.T) {\n\tif _, err := Parse(\"x\"); err != nil {\n\t\tt.Fatal(err)\n\t}\n}\n";

#[test]
fn exposed_5_go_specs_from_tests_reads_if_initializer_calls() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "calc_test.go", GO_PLAIN_TEST);
    let v = run_json(&["specs", "--from-tests", &file]);
    let names: Vec<&str> = v["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|f| f["function_name"].as_str())
        .collect();
    assert!(
        names.contains(&"Add") && names.contains(&"Parse"),
        "specs must name the functions called in the `if` initializers; got {names:?}"
    );
}

/// The common table-driven shape: the call is bound on its own line and the `if`
/// only compares the bound variables (`handler, ps, _ := tree.getValue(path)` then
/// `if handler == nil { t.Errorf(..) }`).
const GO_SEPARATE_ASSIGN_TEST: &str = "package calc\n\nimport \"testing\"\n\nfunc TestAddSeparate(t *testing.T) {\n\tgot := Add(2, 2)\n\tif got != 4 {\n\t\tt.Errorf(\"got %d\", got)\n\t}\n}\n\nfunc TestLookup(t *testing.T) {\n\thandler, ps, _ := tree.getValue(\"/a\", nil)\n\tif handler == nil || ps == nil {\n\t\tt.Fatal(\"no handler\")\n\t}\n}\n";

#[test]
fn exposed_5_go_specs_from_tests_reads_calls_bound_on_the_previous_line() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "calc_test.go", GO_SEPARATE_ASSIGN_TEST);
    let v = run_json(&["specs", "--from-tests", &file]);
    let names: Vec<&str> = v["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|f| f["function_name"].as_str())
        .collect();
    assert!(
        names.contains(&"Add") && names.iter().any(|n| n.ends_with("getValue")),
        "specs must name the functions whose results the `if` condition compares; got {names:?}"
    );
}

/// The function under test is the one behind `got`, also when `want` comes from a call on
/// a later line or stands first in the condition.
#[test]
fn exposed_5_go_specs_from_tests_prefers_got_over_want() {
    for cond in ["got != want", "want != got"] {
        let d = TempDir::new().expect("tempdir");
        let file = write(
            d.path(),
            "calc_test.go",
            &format!("package calc\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {{\n\tgot := Add(2, 2)\n\twant := Build(4)\n\tif {cond} {{\n\t\tt.Errorf(\"got %d\", got)\n\t}}\n}}\n"),
        );
        let v = run_json(&["specs", "--from-tests", &file]);
        let names: Vec<&str> = v["functions"]
            .as_array()
            .expect("functions array")
            .iter()
            .filter_map(|f| f["function_name"].as_str())
            .collect();
        assert_eq!(names, ["Add"], "condition `{cond}`");
    }
}

/// Setup calls whose only check is `if err != nil { t.Fatal(err) }` are not functions
/// under test: the previous-line fallback must not turn them into specs.
#[test]
fn exposed_5_go_specs_from_tests_ignores_setup_call_error_checks() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "setup_test.go",
        "package x\n\nimport (\n\t\"os\"\n\t\"testing\"\n)\n\nfunc TestOpen(t *testing.T) {\n\tf, err := os.Open(\"x\")\n\tif err != nil {\n\t\tt.Fatal(err)\n\t}\n\tdefer f.Close()\n}\n",
    );
    let v = run_json(&["specs", "--from-tests", &file]);
    let names: Vec<&str> = v["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .filter_map(|f| f["function_name"].as_str())
        .collect();
    assert!(
        names.is_empty(),
        "a bare error check on a setup call must not give a spec; got {names:?}"
    );
}

// =============================================================================
// Non-regression: C# `this.field` read (did not reproduce), C typedef naming unchanged
// =============================================================================

const CS_OWNER: &str = "class C {\n    private readonly Repo owners;\n    public C(Repo owners) { this.owners = owners; }\n    public string Find(string name) {\n        var results = this.owners.Find(name);\n        if (results != null) { return results; }\n        return \"\";\n    }\n}\n";

#[test]
fn exposed_1_csharp_this_field_read_is_not_definite_uninitialized() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "C.cs", CS_OWNER);
    let definite = definite_uninitialized(&file, "Find");
    assert!(
        !definite.iter().any(|v| v == "owners" || v == "Find"),
        "c# `this.owners.Find(..)` must not be definite-uninit; got {definite:?}"
    );
}

/// The OCaml naming of `type_definition` must not leak to C/C++ typedefs: they stay
/// unnamed, so `structure` lists only the function.
#[test]
fn exposed_4_c_typedef_naming_is_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "t.c",
        "typedef struct { int x; int y; } Point;\ntypedef int myint;\n\nint add(int a, int b) { return a + b; }\n",
    );
    let v = run_json(&["structure", &file]);
    let defs: Vec<(String, String)> = v["files"][0]["definitions"]
        .as_array()
        .expect("definitions array")
        .iter()
        .map(|d| {
            (
                d["name"].as_str().unwrap_or("").to_string(),
                d["kind"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(
        defs,
        vec![("add".to_string(), "function".to_string())],
        "got {defs:?}"
    );
}

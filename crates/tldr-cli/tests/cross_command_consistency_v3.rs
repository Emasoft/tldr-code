//! cross-command-consistency-v3 — regression tests for 3 phase-5 audit bugs:
//!
//! - **P5.BUG-N1 (HIGH)**: `tldr extract` on cpp `.h` files extracted classes
//!   as functions with `return_type: "class"` and `classes: []` because the
//!   CLI dropped `--lang` on the floor and the autodetect always classified
//!   `.h` as C. Real C++ projects keep public headers as `.h` next to
//!   `.cpp` translation units (e.g. `tinyxml2.h` / `tinyxml2.cpp`); the C
//!   tree-sitter grammar then mis-parsed `class Foo {…}` declarations and
//!   the entire class enumeration was missed. The fix forwards the
//!   resolved language hint to `extract_file_with_lang` and adds
//!   `Language::from_path_with_siblings` so headers next to C++ sources
//!   are auto-classified as C++.
//!
//! - **P5.BUG-N2 (MED)**: `tldr complexity` and `tldr explain` reported
//!   different cyclomatic numbers for the same function (e.g. Flask.run:
//!   13 vs 12, Flask.full_dispatch_request: 6 vs 5). Two implementations
//!   existed: the canonical `tldr_core::calculate_complexity` (used by
//!   `tldr complexity`) and a private `compute_complexity` walker in
//!   `commands/remaining/explain.rs` that under-counted boolean operator
//!   decision points. The fix has explain delegate the cyclomatic value to
//!   `calculate_complexity`, keeping the local walker only for fields
//!   unique to `ComplexityInfo` (`num_blocks`, `num_edges`, `has_loops`).
//!
//! - **P5.BUG-N3 (MED)**: `tldr impact Class.method` errored "Function not
//!   found" while `tldr whatbreaks Class.method` accepted the same name
//!   (whatbreaks just hid the underlying error inside a sub-result).
//!   `impact_analysis` matched a candidate against the target only one
//!   way (strip the qualifier on the candidate); a user-typed
//!   `Flask.run` against a graph emitting bare `run` therefore failed.
//!   The fix introduces `names_match` which accepts both directions and
//!   tail-on-tail when the user explicitly qualified the target.
//!
//! TRDD-2U7D9PNS: the deeper checks of these tests used to read upstream clones under
//! `/tmp/repos` and silently RETURNED when a clone was missing; they now run on inline
//! fixtures with the same code shape (numeric thresholds scaled to the fixture).

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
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

/// Run `tldr <args>` and parse stdout as JSON. Fails the test on non-zero exit.
fn run_json(args: &[&str]) -> Value {
    let out = tldr_cmd()
        .args(args)
        .args(["--format", "json", "-q"])
        .output()
        .map_err(|e| format!("spawn {:?}: {}", args, e))
        .expect("spawn tldr");
    assert!(
        out.status.success(),
        "tldr {:?} failed: stderr={}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .map_err(|e| {
            format!(
                "tldr {:?} JSON parse failed: {}\nstdout={}",
                args,
                e,
                String::from_utf8_lossy(&out.stdout)
            )
        })
        .expect("JSON output")
}

/// Run `tldr <args>` and return (status, stdout, stderr).
fn run_raw(args: &[&str]) -> (bool, String, String) {
    let out = tldr_cmd()
        .args(args)
        .args(["--format", "json", "-q"])
        .output()
        .map_err(|e| format!("spawn {:?}: {}", args, e))
        .expect("spawn tldr");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// tinyxml2.h shape: one base class and five derived classes, namespace wrapping.
const TINYXML2_H: &str = "#pragma once\nnamespace tinyxml2 {\nclass XMLNode {\npublic:\n    const char* Value() const;\n};\nclass XMLText : public XMLNode {\npublic:\n    bool CData() const;\n};\nclass XMLComment : public XMLNode {\npublic:\n    int Kind() const;\n};\nclass XMLDeclaration : public XMLNode {\npublic:\n    int Decl() const;\n};\nclass XMLUnknown : public XMLNode {\npublic:\n    int Unk() const;\n};\nclass XMLElement : public XMLNode {\npublic:\n    const char* Name() const;\n};\n}\n";
const TINYXML2_CPP: &str = "#include \"tinyxml2.h\"\nnamespace tinyxml2 {\nconst char* XMLNode::Value() const { return \"v\"; }\n}\n";

/// A Flask-shaped python module: `__init__`, two dispatchers (try/except, boolean
/// operators) and a `run` with nine decision points.
const FLASK_APP_PY: &str = "class Flask:\n    def __init__(self, name, debug=False):\n        self.name = name\n        self.debug = debug\n        self.handlers = {}\n\n    def dispatch_request(self, request):\n        rule = self.handlers.get(request)\n        if rule is None or not callable(rule):\n            return None\n        return rule(request)\n\n    def full_dispatch_request(self, request):\n        rv = self.preprocess(request)\n        if rv is None:\n            try:\n                rv = self.dispatch_request(request)\n            except KeyError as exc:\n                rv = self.handle_error(exc)\n        return rv\n\n    def preprocess(self, request):\n        return None\n\n    def handle_error(self, exc):\n        return str(exc)\n\n    def run(self, host=None, port=None, debug=None, load_dotenv=True, **options):\n        if host is None and port is None:\n            host, port = \"127.0.0.1\", 5000\n        if debug is not None and debug or self.debug:\n            options.setdefault(\"use_reloader\", True)\n        for key in options:\n            if key == \"threaded\" and options[key] and load_dotenv:\n                self.debug = True\n        return self.full_dispatch_request(host)\n\n\ndef main():\n    app = Flask(\"demo\")\n    return app.run()\n";

// =============================================================================
// P5.BUG-N1: extract on cpp .h files honors --lang and sibling autodetect
// =============================================================================

/// `tldr extract` on a C++ `.h` header next to `.cpp` siblings must use the
/// C++ grammar — language must be `cpp`, classes must be enumerated, and no
/// function entries must leak with `return_type == "class"`.
///
/// review-followup-v1 (Concern 5): synthetic fallback added so this test
/// exercises the `from_path_with_siblings` autodetect path even on CI
/// machines without the `/tmp/repos/cpp-tinyxml2` corpus. The deeper signal
/// (≥6 classes, no class-as-fn leakage) used to run only when that corpus was
/// present; it now runs on an inline tinyxml2-shaped fixture (TRDD-2U7D9PNS).
#[test]
fn test_n1_extract_cpp_h_uses_cpp_parser() {
    // Synthetic path — always runs. Creates `foo.cpp` and `foo.h` so
    // sibling-based language detection picks cpp for the .h file.
    let tmp = TempDir::new().expect("tempdir");
    let cpp_path = tmp.path().join("foo.cpp");
    let h_path = tmp.path().join("foo.h");
    std::fs::write(&cpp_path, "class Foo {};\n").expect("write foo.cpp");
    std::fs::write(&h_path, "class Bar {\npublic:\n    void method();\n};\n").expect("write foo.h");
    let v = run_json(&["extract", h_path.to_str().unwrap()]);
    let lang = v
        .get("language")
        .and_then(|l| l.as_str())
        .expect("extract synthetic: missing /language");
    assert_eq!(
        lang, "cpp",
        "synthetic foo.h next to foo.cpp must autodetect as cpp, got {:?}",
        lang
    );
    let class_count = v
        .get("classes")
        .and_then(|c| c.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert!(
        class_count >= 1,
        "synthetic foo.h: expected >= 1 class, got {}; classes={:?}",
        class_count,
        v.get("classes")
    );
    // Deeper signal on the tinyxml2-shaped fixture.
    let d = TempDir::new().expect("tempdir");
    let header = put(d.path(), "tinyxml2.h", TINYXML2_H);
    put(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    let v = run_json(&["extract", &header]);
    let lang = v
        .get("language")
        .and_then(|l| l.as_str())
        .expect("extract: missing /language");
    assert_eq!(
        lang, "cpp",
        "expected language=cpp for tinyxml2.h (sibling .cpp present), got {:?}; \
         the C grammar mis-parses C++ headers and produces zero classes plus \
         class-as-function leakage",
        lang
    );
    let class_count = v
        .get("classes")
        .and_then(|c| c.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        class_count,
        6,
        "expected the 6 classes of tinyxml2.h, \
         got {}; classes array: {:?}",
        class_count,
        v.get("classes")
    );
    // No `functions[]` entry should have `return_type == "class"`.
    let class_as_fn: Vec<&Value> = v
        .get("functions")
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .filter(|f| {
                    f.get("return_type")
                        .and_then(|r| r.as_str())
                        .map(|s| s == "class")
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        class_as_fn.is_empty(),
        "expected zero functions with return_type=class (the C-grammar leakage), \
         found {} such entries: {:?}",
        class_as_fn.len(),
        class_as_fn
    );
}

/// The macro-prefixed form of the same header (`class TINYXML2_LIB XMLNode`, the real
/// tinyxml2.h spelling): the classes must be listed under their own names and must not
/// leak into `functions[]` as `return_type: "class ..."` entries.
#[test]
#[ignore = "product bug: `tldr extract` on `class TINYXML2_LIB XMLNode {..}` (macro-prefixed export attribute) names all 6 classes `TINYXML2_LIB` and also lists them in functions[] with return_type `class TINYXML2_LIB`"]
fn test_n1_extract_cpp_macro_prefixed_classes_are_named_and_not_functions() {
    let d = TempDir::new().expect("tempdir");
    let header = put(
        d.path(),
        "tinyxml2.h",
        &TINYXML2_H.replace("class XML", "class TINYXML2_LIB XML"),
    );
    put(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    let v = run_json(&["extract", &header]);
    let mut names: Vec<&str> = v["classes"]
        .as_array()
        .expect("classes array")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "XMLComment",
            "XMLDeclaration",
            "XMLElement",
            "XMLNode",
            "XMLText",
            "XMLUnknown"
        ],
        "classes: {}",
        v["classes"]
    );
    let leaked = v["functions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|f| {
                    f["return_type"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("class"))
                })
                .count()
        })
        .unwrap_or(0);
    assert_eq!(leaked, 0, "functions[]: {}", v["functions"]);
}

/// `tldr extract --lang cpp` must honor the explicit hint regardless of the
/// file extension's canonical mapping (`.h` -> C). Direct test of the CLI
/// flag forwarding that was previously dropped on the floor.
///
/// review-followup-v1 (Concern 5): synthetic fallback exercises the
/// `--lang cpp` flag even without `/tmp/repos`. No sibling .cpp present —
/// the explicit flag drives the parser. The tinyxml2-shaped header (alone in its
/// folder, no sibling) is checked the same way (TRDD-2U7D9PNS).
#[test]
fn test_n1_extract_lang_flag_honored() {
    // Synthetic path — always runs.
    let tmp = TempDir::new().expect("tempdir");
    let h_path = tmp.path().join("bar.h");
    std::fs::write(&h_path, "class Bar {\npublic:\n    void method();\n};\n").expect("write bar.h");
    let v = run_json(&["extract", "--lang", "cpp", h_path.to_str().unwrap()]);
    let lang = v
        .get("language")
        .and_then(|l| l.as_str())
        .expect("extract synthetic --lang: missing /language");
    assert_eq!(
        lang, "cpp",
        "synthetic bar.h with --lang cpp must report cpp, got {:?}",
        lang
    );
    // tinyxml2-shaped header, no sibling .cpp: without the flag it is C.
    let d = TempDir::new().expect("tempdir");
    let header = put(d.path(), "tinyxml2.h", TINYXML2_H);
    let plain = run_json(&["extract", &header]);
    assert_eq!(
        plain["language"].as_str(),
        Some("c"),
        "control: without the flag and without a sibling .cpp the header is C"
    );
    let v = run_json(&["extract", "--lang", "cpp", &header]);
    let lang = v
        .get("language")
        .and_then(|l| l.as_str())
        .expect("extract: missing /language");
    assert_eq!(
        lang, "cpp",
        "explicit --lang cpp must override extension-based detection; got {:?}",
        lang
    );
}

// =============================================================================
// P5.BUG-N2: complexity and explain agree on cyclomatic
// =============================================================================

/// For multiple Flask methods, `tldr complexity` and `tldr explain` must
/// report the same cyclomatic number. The audit observed disagreement on
/// at least 3 of 4 methods (only Flask.__init__ matched accidentally).
///
/// review-followup-v1 (Concern 5): synthetic fallback added so this test
/// exercises the agreement contract on a Python function with KNOWN
/// branches even without `/tmp/repos/flask`. The Flask method table now runs on a
/// Flask-shaped fixture instead of the clone (TRDD-2U7D9PNS).
#[test]
fn test_n2_cyclomatic_complexity_explain_agree() {
    // Synthetic path — always runs. Python function with if/elif/else
    // chain has a deterministic cyclomatic count. The exact value is
    // delegated to the canonical complexity walker; the contract here is
    // that explain and complexity agree on it.
    let tmp = TempDir::new().expect("tempdir");
    let py_path = tmp.path().join("synth_branchy.py");
    let src = r#"
def branchy(x, y):
    if x > 0:
        if y > 0:
            return 1
        elif y < 0:
            return 2
        else:
            return 3
    elif x < 0:
        if y > 0 and x < -1:
            return 4
        return 5
    else:
        return 6
"#;
    std::fs::write(&py_path, src).expect("write synth_branchy.py");
    let cmplx = run_json(&["complexity", py_path.to_str().unwrap(), "branchy"]);
    let cmplx_cyc = cmplx
        .get("cyclomatic")
        .and_then(|v| v.as_u64())
        .expect("synthetic complexity: missing cyclomatic");
    let expl = run_json(&["explain", py_path.to_str().unwrap(), "branchy"]);
    let expl_cyc = expl
        .pointer("/complexity/cyclomatic")
        .and_then(|v| v.as_u64())
        .expect("synthetic explain: missing /complexity/cyclomatic");
    assert_eq!(
        cmplx_cyc, expl_cyc,
        "synthetic branchy: cyclomatic mismatch complexity={} explain={} \
         (single source of truth contract)",
        cmplx_cyc, expl_cyc
    );
    // Flask-shaped fixture.
    let d = TempDir::new().expect("tempdir");
    let app_path = put(d.path(), "src/flask/app.py", FLASK_APP_PY);
    // Cover the audit's full disagreement table plus __init__ as a control.
    // (method, cyclomatic number of the fixture)
    let methods = [
        ("Flask.__init__", 1u64),
        ("Flask.dispatch_request", 3),
        ("Flask.full_dispatch_request", 3),
        ("Flask.run", 10),
    ];
    for (method, expected) in &methods {
        let cmplx = run_json(&["complexity", &app_path, method]);
        let cmplx_cyc = cmplx
            .get("cyclomatic")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("complexity {}: missing cyclomatic", method))
            .expect("complexity cyclomatic");
        let expl = run_json(&["explain", &app_path, method]);
        let expl_cyc = expl
            .pointer("/complexity/cyclomatic")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("explain {}: missing /complexity/cyclomatic", method))
            .expect("explain cyclomatic");
        assert_eq!(
            cmplx_cyc, expl_cyc,
            "cyclomatic mismatch for {}: complexity={} explain={} \
             (the two commands must share a single source of truth)",
            method, cmplx_cyc, expl_cyc
        );
        assert_eq!(
            cmplx_cyc, *expected,
            "cyclomatic number of {} in the fixture",
            method
        );
    }
}

// =============================================================================
// P5.BUG-N3: impact accepts qualified Class.method names
// =============================================================================

/// `tldr impact Flask.run <flask>` must succeed (no
/// "Function not found"). The previous one-direction matcher rejected
/// every user-typed `Class.method` query against a graph emitting bare
/// method names.
#[test]
fn test_n3_impact_accepts_qualified_names() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "src/flask/app.py", FLASK_APP_PY);
    let root = d.path().display().to_string();
    let v = run_json(&["impact", "Flask.run", &root]);
    // The report's `targets` field is a map keyed by `<file>:<func>`. At
    // least one entry must identify a `run` method in the flask source
    // tree (we don't pin the exact key shape — the contract is "the
    // command no longer errors on Class.method").
    let targets = v
        .get("targets")
        .and_then(|t| t.as_object())
        .expect("impact: missing /targets");
    assert!(
        !targets.is_empty(),
        "impact Flask.run returned zero targets; report: {:?}",
        v
    );
    let any_run = targets.iter().any(|(key, val)| {
        let key_has_run = key.contains("run");
        let func_field = val.get("function").and_then(|f| f.as_str()).unwrap_or("");
        key_has_run
            && (func_field == "run" || func_field == "Flask.run" || func_field.ends_with(".run"))
    });
    assert!(
        any_run,
        "expected a target identifying Flask.run (key contains 'run' and \
         function field is `run` / `Flask.run` / `*.run`); got: {:?}",
        targets
    );
}

/// Symmetry check: every name accepted by `whatbreaks` (whose Function-
/// target detection has historically tolerated more shapes) must also be
/// accepted by `impact`. We assert both commands return a non-zero exit
/// status for the same target.
#[test]
fn test_n3_impact_whatbreaks_name_parity() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "src/flask/app.py", FLASK_APP_PY);
    let root = d.path().display().to_string();
    // Names typed by users when copy-pasting from `tldr structure`,
    // `tldr complexity`, `tldr explain` output. All four are expected to
    // resolve consistently across both commands.
    let names = [
        "Flask.run",
        "run",
        "Flask.dispatch_request",
        "dispatch_request",
    ];
    let mut wb_accepted = 0;
    for name in &names {
        let (wb_ok, _, wb_err) = run_raw(&["whatbreaks", name, &root]);
        let (imp_ok, _, imp_err) = run_raw(&["impact", name, &root]);
        // Whatever shapes whatbreaks accepts, impact must accept too.
        // We only enforce parity when whatbreaks accepts the name —
        // otherwise the input is genuinely unresolvable and impact is
        // free to error.
        if wb_ok {
            wb_accepted += 1;
            assert!(
                imp_ok,
                "name parity broken for {:?}: whatbreaks succeeded but impact failed.\n\
                 whatbreaks stderr: {}\n\
                 impact stderr: {}",
                name, wb_err, imp_err
            );
        }
    }
    // The parity branch must really have run: the fixture defines all four names.
    assert_eq!(wb_accepted, 4, "whatbreaks must accept the 4 fixture names");
}
